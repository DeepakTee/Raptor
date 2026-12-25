//! Running one statement: streaming its results, its limits, and stopping it.
//!
//! A session is idle, or it runs one statement. A run that is to stop goes on
//! until the server has ended it, and what still arrives is thrown away. Only
//! then can the session take the next statement (RUN-4, RUN-5).

use std::{
    pin::pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use mysql_async::{Conn, Opts, OptsBuilder, consts::StatusFlags, prelude::Queryable};
use tokio::sync::Notify;

use super::{columns, error};
use crate::{
    Canceller, DbError, ErrorKind, Limits, ResultPart, ResultSink, Route, RowBatch, RowLimitUse,
    RunId, RunSummary, Stage, Statement, StopReason, Warning,
};

/// Rows are sent on in groups of at most this many, or this many bytes.
const BATCH_ROWS: usize = 1024;
const BATCH_BYTES: u64 = 1024 * 1024;
/// A group that is not full is sent on after this time.
const BATCH_TIME: Duration = Duration::from_millis(50);
/// What a value costs besides its bytes.
const VALUE: u64 = RowBatch::VALUE_COST as u64;
/// How long a cancel may take before the user hears about it (RUN-6).
const CANCEL_PATIENCE: Duration = Duration::from_secs(5);
/// The value of `sql_select_limit` that means "no limit".
const NO_LIMIT: u64 = u64::MAX;
/// Warnings that are read for one statement.
const WARNINGS: usize = 100;

/// Why a run is to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    User,
    /// It has taken longer than its time limit.
    Time,
    /// The result is as large as it may be.
    Memory,
    /// The server sends rows beyond the limit.
    Rows,
    /// Nobody reads the result any more.
    Unread,
}

#[derive(Default)]
struct State {
    run: Option<RunId>,
    why: Option<Why>,
    /// A `KILL` is on its way, and nobody knows whether it has hit yet.
    sending: bool,
    /// A `KILL` was sent during this run.
    sent: bool,
}

/// What a session and those who stop it share.
pub(super) struct Control {
    /// For the connection that sends the `KILL`.
    options: Opts,
    connection_id: u64,
    patience: Duration,
    state: Mutex<State>,
    changed: Notify,
    /// Keeps a tunnel open for as long as the session lives (CON-3).
    _route: Route,
}

impl Control {
    pub fn new(
        options: OptsBuilder,
        connection_id: u64,
        patience: Duration,
        route: Route,
    ) -> Arc<Self> {
        // The schema may be gone by then.
        let options = options.db_name(None::<String>).into();
        let (state, changed) = (Mutex::default(), Notify::new());
        Arc::new(Self { options, connection_id, patience, state, changed, _route: route })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until the state is as wanted.
    async fn until(&self, wanted: impl Fn(&mut State) -> bool) {
        loop {
            // Made before looking, so that no change is missed.
            let changed = self.changed.notified();
            if wanted(&mut self.state()) {
                return;
            }
            changed.await;
        }
    }

    fn begin(self: &Arc<Self>, run: RunId) -> Running {
        *self.state() = State { run: Some(run), ..State::default() };
        Running { control: self.clone(), run }
    }

    /// Stops a run over a connection of its own. Returns once `KILL` was sent,
    /// or if the run has ended by itself.
    async fn kill(self: Arc<Self>, run: RunId, why: Why) -> Result<(), DbError> {
        let connecting = crate::timeout(self.patience, Conn::new(self.options.clone())).await;
        let mut conn = connecting.ok_or_else(late)?.map_err(error::connecting)?;
        let is_current = {
            let mut state = self.state();
            let is_current = state.run == Some(run) && !state.sending;
            if is_current {
                state.why.get_or_insert(why);
                (state.sending, state.sent) = (true, true);
            }
            is_current
        };
        let mut result = Ok(());
        if is_current {
            self.changed.notify_waiters();
            let text = format!("KILL QUERY {}", self.connection_id);
            let killed = crate::timeout(self.patience, conn.query_drop(text)).await;
            result = killed.ok_or_else(late).and_then(|r| r.map_err(error::running));
            self.state().sending = false;
            self.changed.notify_waiters();
        }
        let _ = conn.disconnect().await;
        result
    }
}

fn late() -> DbError {
    DbError::new(Stage::Statement, "The server did not answer in time.")
        .with_kind(ErrorKind::TimedOut)
}

/// Stops runs from outside. Keeps nothing open.
pub(super) struct Stopper(pub Weak<Control>);

#[async_trait]
impl Canceller for Stopper {
    async fn cancel(&self, run: RunId) -> Result<(), DbError> {
        let Some(control) = self.0.upgrade() else { return Ok(()) };
        if control.state().run != Some(run) {
            return Ok(());
        }
        // On its own, because half a `KILL` would leave the session waiting.
        let killed = crate::spawn(control.clone().kill(run, Why::User)).await;
        killed.unwrap_or_else(|_| Err(late()))?;
        let ended = control.until(|state| state.run != Some(run));
        crate::timeout(CANCEL_PATIENCE, ended).await.ok_or_else(|| {
            let text = "The server has not stopped the statement yet.";
            DbError::new(Stage::Statement, text).with_kind(ErrorKind::StillRunning)
        })
    }
}

/// A run, from its start until the server has ended it.
struct Running {
    control: Arc<Control>,
    run: RunId,
}

impl Drop for Running {
    /// Also if the work was stopped halfway.
    fn drop(&mut self) {
        *self.control.state() = State::default();
        self.control.changed.notify_waiters();
    }
}

impl Running {
    fn why(&self) -> Option<Why> {
        self.control.state().why
    }

    /// Stops it from inside. Does not wait.
    fn stop(&self, why: Why) {
        {
            let mut state = self.control.state();
            if state.why.is_some() {
                return;
            }
            state.why = Some(why);
        }
        self.control.changed.notify_waiters();
        // If this fails, the rest is read and thrown away.
        drop(crate::spawn(self.control.clone().kill(self.run, why)));
    }

    /// Ends it. No `KILL` can start after this, and none is on its way. Says why
    /// it was to stop, and whether a `KILL` was sent.
    async fn end(self) -> (Option<Why>, bool) {
        let mut found = (None, false);
        let cell = Mutex::new(&mut found);
        self.control
            .until(|state| {
                if state.sending {
                    return false;
                }
                state.run = None;
                if let Ok(mut found) = cell.lock() {
                    **found = (state.why, state.sent);
                }
                true
            })
            .await;
        found
    }
}

/// What is known of the session itself.
pub(super) struct Settings {
    /// The value of `sql_select_limit`. `None` if a change of it failed.
    limit: Option<u64>,
    pub in_transaction: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { limit: Some(NO_LIMIT), in_transaction: false }
    }
}

/// Runs a statement. Gives the connection back unless it is lost.
pub(super) async fn run(
    mut conn: Conn,
    control: &Arc<Control>,
    settings: &mut Settings,
    statement: &Statement,
    limits: Limits,
    out: &ResultSink,
) -> (Option<Conn>, Result<RunSummary, DbError>) {
    let running = control.begin(statement.run);
    let timer = limits.time.map(|time| {
        let (control, run) = (control.clone(), statement.run);
        crate::spawn(async move {
            crate::sleep(time).await;
            let _ = control.kill(run, Why::Time).await;
        })
    });
    let mut stream = Stream {
        running: &running,
        limits,
        limit_use: statement.row_limit,
        out,
        summary: RunSummary::default(),
        unsent: false,
    };
    let started = Instant::now();
    let mut result = stream.run(&mut conn, settings, &statement.text, started).await;
    let (mut summary, unsent) = (stream.summary, stream.unsent);
    if summary.elapsed.is_zero() {
        summary.elapsed = started.elapsed();
    }
    let (why, sent) = running.end().await;
    if let Some(timer) = timer {
        timer.stop();
    }
    let kind = result.as_ref().err().map(|error| error.kind.clone());
    if kind == Some(ErrorKind::ConnectionLost) {
        settings.in_transaction = false;
        return (None, result.map(|()| summary));
    }
    let mut conn = Some(conn);
    if sent || result.is_err() {
        // Takes a `KILL` that came too late, and says whether a failed statement
        // has ended the transaction.
        match settle(conn.as_mut(), control.patience).await {
            Some(in_transaction) => settings.in_transaction = in_transaction,
            None => conn = None,
        }
    } else {
        settings.in_transaction = summary.in_transaction;
    }
    summary.in_transaction = settings.in_transaction && conn.is_some();
    let stopped = kind == Some(ErrorKind::Cancelled) || (result.is_ok() && unsent);
    if stopped {
        result = match why {
            Some(Why::Memory | Why::Rows) => Ok(()),
            Some(Why::Time) => Err(DbError::new(
                Stage::Statement,
                "The statement took longer than it may, and was stopped.",
            )
            .with_kind(ErrorKind::TimedOut)),
            Some(Why::User | Why::Unread) => {
                let text = "The statement was cancelled.";
                Err(DbError::new(Stage::Statement, text).with_kind(ErrorKind::Cancelled))
            }
            // Somebody else has stopped it, so the server's words count.
            None => result,
        };
    }
    let result = result.map(|()| summary).map_err(|e| at_position(e, &statement.text));
    (conn, result)
}

/// Makes sure that the session answers. Says whether a transaction is open, or
/// `None` if the connection is lost.
async fn settle(conn: Option<&mut Conn>, patience: Duration) -> Option<bool> {
    let conn = conn?;
    for _ in 0..5 {
        match crate::timeout(patience, conn.ping()).await?.map_err(error::running) {
            Ok(()) => return Some(is_in_transaction(conn)),
            Err(error) if error.kind == ErrorKind::Cancelled => {}
            Err(_) => return None,
        }
    }
    None
}

fn is_in_transaction(conn: &Conn) -> bool {
    let status = conn.last_ok_packet().map(|ok| ok.status_flags());
    status.is_some_and(|status| status.contains(StatusFlags::SERVER_STATUS_IN_TRANS))
}

struct Stream<'a> {
    running: &'a Running,
    limits: Limits,
    limit_use: RowLimitUse,
    out: &'a ResultSink,
    summary: RunSummary,
    /// Something was thrown away because the run was to stop.
    unsent: bool,
}

impl Stream<'_> {
    async fn run(
        &mut self,
        conn: &mut Conn,
        settings: &mut Settings,
        text: &str,
        started: Instant,
    ) -> Result<(), DbError> {
        // Before every kind of statement, so that it does not come between a
        // write and a `SELECT ROW_COUNT()` (RUN-2). One row more shows whether
        // the limit cuts something off (RUN-3).
        let limit = self.limits.rows.filter(|_| self.limit_use != RowLimitUse::Lift);
        let limit = limit.map_or(NO_LIMIT, |rows| rows.saturating_add(1));
        if settings.limit != Some(limit) {
            settings.limit = None;
            let text = format!("SET SESSION sql_select_limit = {limit}");
            conn.query_drop(text).await.map_err(error::running)?;
            settings.limit = Some(limit);
        }
        self.read(conn, text).await.map_err(error::running)?;
        self.summary.elapsed = started.elapsed();
        self.summary.in_transaction = is_in_transaction(conn);
        if conn.get_warnings() > 0 && self.running.why().is_none() {
            let text = format!("SHOW WARNINGS LIMIT {WARNINGS}");
            match conn.query::<(String, u32, String), _>(text).await.map_err(error::running) {
                Ok(rows) => {
                    let warning = |(_, code, message): (_, u32, _)| Warning {
                        code: code.to_string(),
                        message,
                    };
                    self.summary.warnings = rows.into_iter().map(warning).collect();
                }
                // The statement itself has worked, and the next one will notice.
                Err(_) => self.summary.warnings.clear(),
            }
        }
        Ok(())
    }

    async fn read(&mut self, conn: &mut Conn, text: &str) -> mysql_async::Result<()> {
        let mut result = conn.query_iter(text).await?;
        // A procedure may return several results.
        while let Some(columns) = result.columns() {
            if columns.is_empty() {
                self.summary.affected_rows = result.affected_rows();
                // Moves on to the next result.
                while result.next().await?.is_some() {}
                continue;
            }
            self.send(ResultPart::Columns(columns.iter().map(columns::meta).collect())).await;
            let ended = self.rows(&mut result, columns.len()).await;
            let stopped = match self.running.why() {
                Some(Why::Memory) => StopReason::MemoryLimit,
                _ => self.summary.stopped,
            };
            self.summary.stopped = stopped;
            if ended.is_ok() || matches!(self.running.why(), Some(Why::Memory | Why::Rows)) {
                let _ = self.out.send(ResultPart::End(stopped)).await;
            }
            ended?;
        }
        Ok(())
    }

    async fn rows(
        &mut self,
        result: &mut mysql_async::QueryResult<'_, '_, mysql_async::TextProtocol>,
        columns: usize,
    ) -> mysql_async::Result<()> {
        let limit =
            self.limits.rows.filter(|_| self.limit_use == RowLimitUse::Cut).unwrap_or(NO_LIMIT);
        let (mut count, mut total, mut size) = (0_u64, 0_u64, 0_u64);
        let mut batch = RowBatch::new(columns);
        let mut flush = pin!(tokio::time::sleep(BATCH_TIME));
        loop {
            let row = {
                let mut next = pin!(result.next());
                loop {
                    tokio::select! {
                        biased;
                        row = &mut next => break row?,
                        () = &mut flush, if !batch.is_empty() => {
                            self.flush(&mut batch, columns).await;
                            size = 0;
                        }
                    }
                }
            };
            let Some(row) = row else { break };
            if self.running.why().is_some() {
                self.unsent = true;
                continue;
            }
            count += 1;
            if count > limit {
                self.summary.stopped = StopReason::RowLimit;
                if count > limit + 1 {
                    // The session's limit does not work for this statement.
                    self.flush(&mut batch, columns).await;
                    self.running.stop(Why::Rows);
                }
                continue;
            }
            let values = (0..columns).map(|i| match row.as_ref(i) {
                Some(mysql_async::Value::Bytes(bytes)) => Some(&bytes[..]),
                _ => None,
            });
            let row_size =
                values.clone().map(|v| VALUE + v.map_or(0, <[u8]>::len) as u64).sum::<u64>();
            if batch.is_empty() {
                flush.as_mut().reset(tokio::time::Instant::now() + BATCH_TIME);
            }
            batch.push(values);
            (size, total) = (size + row_size, total + row_size);
            let full = total >= self.limits.bytes;
            if full || batch.len() == BATCH_ROWS || size >= BATCH_BYTES {
                self.flush(&mut batch, columns).await;
                size = 0;
            }
            if full {
                self.running.stop(Why::Memory);
            }
        }
        self.flush(&mut batch, columns).await;
        Ok(())
    }

    async fn flush(&mut self, batch: &mut RowBatch, columns: usize) {
        if !batch.is_empty() {
            let full = std::mem::replace(batch, RowBatch::new(columns));
            self.send(ResultPart::Rows(full)).await;
        }
    }

    /// Waits while the reader is behind (CNC-4), but not longer than the run.
    async fn send(&mut self, part: ResultPart) {
        let stopped = self.running.control.until(|state| state.why.is_some());
        let sent = tokio::select! {
            biased;
            () = stopped => {
                self.unsent = true;
                return;
            }
            sent = self.out.send(part) => sent,
        };
        if sent.is_err() {
            self.unsent = true;
            self.running.stop(Why::Unread);
        }
    }
}

/// Adds the place in the statement, if the server names one.
fn at_position(mut error: DbError, text: &str) -> DbError {
    error.position = error::position(&error, text);
    error
}
