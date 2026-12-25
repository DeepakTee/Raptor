//! Stopping a statement from outside, whatever the engine.
//!
//! A run that is to stop goes on until the server has ended it. Only then can
//! the session take the next statement (RUN-4, RUN-5).

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::Duration,
};

use async_trait::async_trait;
use tokio::sync::Notify;

use crate::{Canceller, DbError, ErrorKind, Route, RunId, Stage};

/// How long a cancel may take before the user hears about it (RUN-6).
const CANCEL_PATIENCE: Duration = Duration::from_secs(5);

/// Why a run is to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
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

/// How an engine tells its server to stop what a session runs.
#[async_trait]
pub(crate) trait Killer: Send + Sync {
    /// Opens the connection that the request needs. Must not stop anything yet.
    async fn prepare(&self) -> Result<Box<dyn Kill>, DbError>;
}

/// A connection that is ready to stop a session's statement.
#[async_trait]
pub(crate) trait Kill: Send {
    /// Stops it. Returns once the request cannot hit anything later.
    async fn kill(&mut self) -> Result<(), DbError>;

    /// Closes the connection.
    async fn close(self: Box<Self>);
}

#[derive(Default)]
struct State {
    run: Option<RunId>,
    why: Option<Why>,
    /// A request is on its way, and nobody knows whether it has hit yet.
    sending: bool,
    /// A request was sent during this run.
    sent: bool,
}

/// What a session and those who stop it share.
pub(crate) struct Control {
    killer: Box<dyn Killer>,
    /// How long the server may take to answer when it has nothing to do.
    pub patience: Duration,
    state: Mutex<State>,
    changed: Notify,
    /// Keeps a tunnel open for as long as the session lives (CON-3).
    _route: Route,
}

impl Control {
    pub fn new(killer: Box<dyn Killer>, patience: Duration, route: Route) -> Arc<Self> {
        let (state, changed) = (Mutex::default(), Notify::new());
        Arc::new(Self { killer, patience, state, changed, _route: route })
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

    pub fn begin(self: &Arc<Self>, run: RunId) -> Running {
        *self.state() = State { run: Some(run), ..State::default() };
        Running { control: self.clone(), run }
    }

    /// Stops a run over a connection of its own. Returns once the request was
    /// sent, or if the run has ended by itself.
    pub async fn kill(self: Arc<Self>, run: RunId, why: Why) -> Result<(), DbError> {
        let preparing = crate::timeout(self.patience, self.killer.prepare()).await;
        let mut killer = preparing.ok_or_else(late)??;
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
            let killed = crate::timeout(self.patience, killer.kill()).await;
            result = killed.ok_or_else(late).and_then(|r| r);
            self.state().sending = false;
            self.changed.notify_waiters();
        }
        killer.close().await;
        result
    }
}

fn late() -> DbError {
    DbError::new(Stage::Statement, "The server did not answer in time.")
        .with_kind(ErrorKind::TimedOut)
}

/// Stops runs from outside. Keeps nothing open.
pub(crate) struct Stopper(pub Weak<Control>);

#[async_trait]
impl Canceller for Stopper {
    async fn cancel(&self, run: RunId) -> Result<(), DbError> {
        let Some(control) = self.0.upgrade() else { return Ok(()) };
        if control.state().run != Some(run) {
            return Ok(());
        }
        // On its own, because half a request would leave the session waiting.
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
pub(crate) struct Running {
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
    pub fn why(&self) -> Option<Why> {
        self.control.state().why
    }

    /// Waits until it is to stop.
    pub async fn stopped(&self) {
        self.control.until(|state| state.why.is_some()).await;
    }

    /// Notes why it is to stop, for a run that can end without the server's
    /// help. Keeps an earlier reason.
    pub fn note(&self, why: Why) {
        self.control.state().why.get_or_insert(why);
        self.control.changed.notify_waiters();
    }

    /// Stops it from inside. Does not wait.
    pub fn stop(&self, why: Why) {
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

    /// Ends it. No request can start after this, and none is on its way. Says
    /// why it was to stop, and whether a request was sent.
    pub async fn end(self) -> (Option<Why>, bool) {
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
