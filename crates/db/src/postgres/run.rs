//! Running one statement: streaming its results, its limits, and stopping it.
//!
//! Rows are fetched in groups from a portal, the server's cursor for one
//! statement. So a result can be cut between two groups without an error. A
//! cancel would do too, but it also ends the user's open transaction.

use std::{
    collections::HashMap,
    io,
    pin::pin,
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use fallible_iterator::FallibleIterator;
use postgres_protocol::{
    IsNull,
    message::{backend::Message, frontend},
};

use super::{
    columns, error,
    wire::{CancelKey, ServerMessage, Wire},
};
use crate::{
    ColumnMeta, DbError, ErrorKind, Limits, Origin, ResultPart, ResultSink, Route, RowBatch,
    RowLimitUse, RunSummary, Stage, Statement, StopReason, TlsSettings, ValueKind, Warning,
    control::{Control, Kill, Killer, Running, Why},
};

/// Rows are asked for, and sent on, in groups of at most this many.
const BATCH_ROWS: usize = 1024;
/// A group is also sent on at this size.
const BATCH_BYTES: u64 = 1024 * 1024;
/// A group that is not full is sent on after this time.
const BATCH_TIME: Duration = Duration::from_millis(50);
/// What a value costs besides its bytes.
const VALUE: u64 = RowBatch::VALUE_COST as u64;
/// Warnings that are kept for one statement.
const WARNINGS: usize = 100;

/// Sends cancel requests, each over a connection of its own.
pub(super) struct CancelRequest {
    pub route: Route,
    pub tls: TlsSettings,
    pub key: CancelKey,
}

#[async_trait]
impl Killer for CancelRequest {
    async fn prepare(&self) -> Result<Box<dyn Kill>, DbError> {
        let wire = Wire::open(&self.route, &self.tls).await.map_err(error::connecting)?;
        Ok(Box::new(ReadyToCancel { wire: Some(wire), key: self.key }))
    }
}

struct ReadyToCancel {
    wire: Option<Wire>,
    key: CancelKey,
}

#[async_trait]
impl Kill for ReadyToCancel {
    async fn kill(&mut self) -> Result<(), DbError> {
        let Some(wire) = self.wire.take() else { return Ok(()) };
        wire.cancel(self.key).await.map_err(|e| error::connecting(e.into()))
    }

    async fn close(self: Box<Self>) {}
}

/// What is known of the session itself.
#[derive(Default)]
pub(super) struct Settings {
    pub in_transaction: bool,
    /// Names of types that are not built in.
    pub types: HashMap<u32, String>,
}

/// Whether the server says that a transaction is open. One that has failed is
/// open too, until it is rolled back.
pub(super) fn is_open(status: u8) -> bool {
    status != b'I'
}

/// Runs a statement. Gives the connection back unless it is lost.
pub(super) async fn run(
    mut wire: Wire,
    control: &Arc<Control>,
    settings: &mut Settings,
    statement: &Statement,
    limits: Limits,
    out: &ResultSink,
) -> (Option<Wire>, Result<RunSummary, DbError>) {
    let running = control.begin(statement.run);
    let timer = limits.time.map(|time| {
        let (control, run) = (control.clone(), statement.run);
        crate::spawn(async move {
            crate::sleep(time).await;
            let _ = control.kill(run, Why::Time).await;
        })
    });
    let rows = limits.rows.filter(|_| statement.row_limit == RowLimitUse::Cut);
    let mut stream = Stream {
        running: &running,
        limits: Limits { rows, ..limits },
        out,
        types: &settings.types,
        summary: RunSummary::default(),
        unsent: false,
        failed: None,
    };
    let started = Instant::now();
    let ended = stream.run(&mut wire, &statement.text).await;
    let Stream { mut summary, unsent, failed, .. } = stream;
    summary.elapsed = started.elapsed();
    let (why, sent) = running.end().await;
    if let Some(timer) = timer {
        timer.stop();
    }
    let Ok(status) = ended else {
        settings.in_transaction = false;
        return (None, Err(error::lost()));
    };
    settings.in_transaction = is_open(status);
    summary.in_transaction = settings.in_transaction;
    let mut result = failed.map_or(Ok(()), |m| Err(error::running(m, &statement.text)));
    if result.as_ref().is_err_and(|e| e.kind == ErrorKind::ConnectionLost) {
        settings.in_transaction = false;
        return (None, result.map(|()| summary));
    }
    let mut wire = Some(wire);
    if sent {
        // Takes a cancel that came too late for this statement.
        let settled = match &mut wire {
            Some(wire) => crate::timeout(control.patience, settle(wire)).await,
            None => None,
        };
        if !matches!(settled, Some(Ok(()))) {
            (wire, settings.in_transaction, summary.in_transaction) = (None, false, false);
        }
    }
    let cancelled = result.as_ref().is_err_and(|e| e.kind == ErrorKind::Cancelled);
    if cancelled || (result.is_ok() && unsent) {
        let stopped = |text: &str, kind| Err(DbError::new(Stage::Statement, text).with_kind(kind));
        result = match why {
            Some(Why::Memory | Why::Rows) => Ok(()),
            Some(Why::Time) => stopped(
                "The statement took longer than it may, and was stopped.",
                ErrorKind::TimedOut,
            ),
            Some(Why::User | Why::Unread) => {
                stopped("The statement was cancelled.", ErrorKind::Cancelled)
            }
            // Somebody else has stopped it, so the server's words count.
            None => result,
        };
    }
    (wire, result.map(|()| summary))
}

/// An empty statement, which works even in a transaction that has failed.
pub(super) async fn settle(wire: &mut Wire) -> io::Result<()> {
    wire.send(|out| frontend::query("", out)).await?;
    while !matches!(wire.next().await?, Message::ReadyForQuery(_)) {}
    Ok(())
}

struct Stream<'a> {
    running: &'a Running,
    limits: Limits,
    out: &'a ResultSink,
    types: &'a HashMap<u32, String>,
    summary: RunSummary,
    /// Something was thrown away because the run was to stop.
    unsent: bool,
    /// What the server had against the statement.
    failed: Option<ServerMessage>,
}

/// The rows that were read and not sent on yet.
struct Rows {
    columns: Vec<ColumnMeta>,
    batch: RowBatch,
    /// The bytes in `batch`, and in the whole result.
    size: u64,
    total: u64,
    count: u64,
}

impl Stream<'_> {
    /// How many rows to ask for next. One more than the limit shows whether it
    /// cuts something off (RUN-3).
    fn group(&self, count: u64) -> i32 {
        let left = self.limits.rows.map_or(u64::MAX, |rows| (rows - rows.min(count)) + 1);
        i32::try_from(left.min(BATCH_ROWS as u64)).unwrap_or(1)
    }

    /// Returns the state of the transaction. Fails only if the connection does.
    async fn run(&mut self, wire: &mut Wire, text: &str) -> io::Result<u8> {
        let first = self.group(0);
        // Without parameters, and with every value as text, so exact numbers
        // stay exact (API-4). The server refuses several statements at once.
        let sent = wire.send(|out| {
            frontend::parse("", text, [], out)?;
            let none = std::iter::empty::<i16>();
            let bound = frontend::bind("", "", none, std::iter::empty::<()>(), no_value, [0], out);
            bound.map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
            frontend::describe(b'P', "", out)?;
            frontend::execute("", first, out)?;
            frontend::flush(out);
            Ok(())
        });
        sent.await?;
        let mut rows: Option<Rows> = None;
        let mut flush = pin!(tokio::time::sleep(BATCH_TIME));
        let mut synced = false;
        loop {
            let message = {
                let mut next = pin!(wire.next());
                loop {
                    let waiting = rows.as_ref().is_some_and(|r| !r.batch.is_empty());
                    tokio::select! {
                        biased;
                        message = &mut next => break message?,
                        () = &mut flush, if waiting => {
                            if let Some(rows) = &mut rows {
                                self.flush(rows).await;
                            }
                        }
                    }
                }
            };
            let mut finished = false;
            match message {
                Message::RowDescription(body) => {
                    let columns: Vec<_> =
                        body.fields().map(|field| Ok(self.meta(&field))).collect()?;
                    self.send(ResultPart::Columns(columns.clone())).await;
                    let batch = RowBatch::new(columns.len());
                    rows = Some(Rows { columns, batch, size: 0, total: 0, count: 0 });
                }
                Message::DataRow(body) => {
                    let Some(rows) = &mut rows else { continue };
                    if rows.batch.is_empty() {
                        flush.as_mut().reset(tokio::time::Instant::now() + BATCH_TIME);
                    }
                    let ranges: Vec<_> = body.ranges().collect()?;
                    let buffer = body.buffer();
                    let values = ranges.into_iter().map(|r| r.and_then(|r| buffer.get(r)));
                    self.row(rows, values).await;
                }
                Message::PortalSuspended => {
                    let count = rows.as_ref().map_or(0, |r| r.count);
                    if self.running.why().is_some() || self.summary.stopped != StopReason::Complete
                    {
                        // Ends the portal, and nothing else.
                        self.unsent |= self.running.why().is_some();
                        finished = true;
                    } else {
                        let next = self.group(count);
                        let more = wire.send(|out| {
                            frontend::execute("", next, out)?;
                            frontend::flush(out);
                            Ok(())
                        });
                        more.await?;
                    }
                }
                Message::CommandComplete(body) => {
                    if rows.is_none() {
                        self.summary.affected_rows = affected(body.tag()?);
                    }
                    finished = true;
                }
                Message::EmptyQueryResponse => finished = true,
                Message::ErrorResponse(body) => {
                    let message = ServerMessage::read(body.fields())?;
                    self.failed.get_or_insert(message);
                    finished = true;
                }
                Message::NoticeResponse(body) => {
                    let ServerMessage { severity, code, message, .. } =
                        ServerMessage::read(body.fields())?;
                    if self.summary.warnings.len() < WARNINGS {
                        // Many notices have no code of their own.
                        let code = if code == "00000" { severity } else { code };
                        self.summary.warnings.push(Warning { code, message });
                    }
                }
                // There is nothing to send, so the server gives up on it.
                Message::CopyInResponse(_) => {
                    wire.send(|out| {
                        frontend::copy_fail("Raptor cannot send data to COPY FROM STDIN.", out)
                    })
                    .await?;
                }
                Message::CopyOutResponse(_) => {
                    let message = "COPY TO STDOUT is not supported. Run the query itself, and \
                                   export its result.";
                    self.failed =
                        Some(ServerMessage { message: message.into(), ..Default::default() });
                    self.running.stop(Why::Unread);
                }
                Message::ReadyForQuery(body) => {
                    if let Some(mut rows) = rows.take() {
                        self.finish(&mut rows).await;
                    }
                    return Ok(body.status());
                }
                _ => {}
            }
            if finished && !synced {
                synced = true;
                wire.send(|out| {
                    frontend::sync(out);
                    Ok(())
                })
                .await?;
            }
        }
    }

    fn meta(&self, field: &postgres_protocol::message::backend::Field<'_>) -> ColumnMeta {
        let oid = field.type_oid();
        let (type_name, kind) = match columns::built_in(oid) {
            Some((name, kind)) => (name.to_owned(), kind),
            None => (self.types.get(&oid).cloned().unwrap_or_default(), ValueKind::Text),
        };
        // Zero is what the server sends for no table, and columns of the system
        // have numbers below it.
        let (table, column) = (field.table_oid(), field.column_id());
        let origin = (table != 0 && column > 0).then_some(Origin::Numbered { table, column });
        ColumnMeta { name: field.name().into(), type_name, kind, table: None, origin }
    }

    async fn row<'v>(&mut self, rows: &mut Rows, values: impl Iterator<Item = Option<&'v [u8]>>) {
        if self.running.why().is_some() {
            self.unsent = true;
            return;
        }
        rows.count += 1;
        if self.limits.rows.is_some_and(|limit| rows.count > limit) {
            self.summary.stopped = StopReason::RowLimit;
            return;
        }
        // Bytes arrive as hex digits, and are kept as what they mean.
        let mut decoded = Vec::with_capacity(rows.columns.len());
        let mut plain = Vec::with_capacity(rows.columns.len());
        for (value, column) in values.zip(&rows.columns) {
            let bytes = value.filter(|_| column.kind == ValueKind::Binary).and_then(columns::bytes);
            decoded.push(bytes);
            plain.push(value);
        }
        let values = plain.iter().zip(&decoded).map(|(value, bytes)| match bytes {
            Some(bytes) => Some(bytes.as_slice()),
            None => *value,
        });
        let size = values.clone().map(|v| VALUE + v.map_or(0, <[u8]>::len) as u64).sum::<u64>();
        rows.batch.push(values);
        rows.size += size;
        rows.total += size;
        let full = rows.total >= self.limits.bytes;
        if full || rows.batch.len() == BATCH_ROWS || rows.size >= BATCH_BYTES {
            self.flush(rows).await;
        }
        if full {
            // The rest of this group is thrown away. No more is asked for.
            self.summary.stopped = StopReason::MemoryLimit;
            self.running.note(Why::Memory);
        }
    }

    async fn flush(&mut self, rows: &mut Rows) {
        rows.size = 0;
        if !rows.batch.is_empty() {
            let empty = RowBatch::new(rows.columns.len());
            let full = std::mem::replace(&mut rows.batch, empty);
            self.send(ResultPart::Rows(full)).await;
        }
    }

    async fn finish(&mut self, rows: &mut Rows) {
        self.flush(rows).await;
        let limited = matches!(self.running.why(), Some(Why::Memory | Why::Rows));
        if limited || (self.failed.is_none() && !self.unsent) {
            let _ = self.out.send(ResultPart::End(self.summary.stopped)).await;
        }
    }

    /// Waits while the reader is behind (CNC-4), but not longer than the run.
    async fn send(&mut self, part: ResultPart) {
        let sent = tokio::select! {
            biased;
            () = self.running.stopped() => {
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

/// There are no parameters, so this is never called.
fn no_value(
    (): (),
    _: &mut bytes::BytesMut,
) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
    Ok(IsNull::Yes)
}

/// The number at the end of an answer such as `INSERT 0 3` or `UPDATE 3`.
fn affected(tag: &str) -> u64 {
    let changes = ["INSERT", "UPDATE", "DELETE", "MERGE", "COPY"];
    let mut words = tag.split(' ');
    let counts = words.next().is_some_and(|verb| changes.contains(&verb));
    words.next_back().filter(|_| counts).and_then(|n| n.parse().ok()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_count_as_affected_rows() {
        for (tag, expected) in [
            ("INSERT 0 3", 3),
            ("UPDATE 12", 12),
            ("DELETE 0", 0),
            ("MERGE 4", 4),
            ("SELECT 7", 0),
            ("CREATE TABLE", 0),
            ("BEGIN", 0),
            ("", 0),
        ] {
            assert_eq!(affected(tag), expected, "{tag}");
        }
    }
}
