//! Job ids, cancellation and the event streams.

use std::{
    collections::HashMap,
    future::Future,
    panic::{AssertUnwindSafe, catch_unwind},
    pin::pin,
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    task::Poll,
};

use raptor_db::RunSummary;

use crate::{Event, EventKind, EventStream, JobId, ServiceError};

/// Locks a mutex whose data a panic elsewhere cannot leave half changed.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a job ends.
pub(crate) type Outcome = Result<Option<RunSummary>, ServiceError>;

/// What is left of a job when its first piece of work is done.
pub(crate) enum Progress {
    /// Nothing: it ends.
    Done,
    /// Other work took it over, and ends it.
    HandedOver,
}

/// Tells a job that nobody wants its answer any more.
#[derive(Clone, Debug)]
pub(crate) struct Stop {
    sender: async_channel::Sender<()>,
    /// Nothing is ever sent: the channel closes.
    receiver: async_channel::Receiver<()>,
    /// Gets a message if somebody asks once more.
    repeat: (async_channel::Sender<()>, async_channel::Receiver<()>),
}

impl Default for Stop {
    fn default() -> Self {
        let (sender, receiver) = async_channel::bounded(1);
        Self { sender, receiver, repeat: async_channel::bounded(1) }
    }
}

impl Stop {
    pub fn set(&self) {
        if !self.sender.close() {
            let _ = self.repeat.0.try_send(());
        }
    }

    /// Waits until it is set once more.
    pub async fn again(&self) {
        let _ = self.repeat.1.recv().await;
    }

    /// Ignores that it was set more than once so far.
    pub fn forget_again(&self) {
        while self.repeat.1.try_recv().is_ok() {}
    }

    pub fn is_set(&self) -> bool {
        self.sender.is_closed()
    }

    /// Waits until it is set.
    pub async fn wait(&self) {
        let _ = self.receiver.recv().await;
    }

    /// Does work until it is done or nobody wants it. Then drops it halfway, so
    /// the work must allow that.
    pub async fn or<T>(&self, work: impl Future<Output = T>) -> Result<T, ServiceError> {
        let (mut work, mut stopped) = (pin!(work), pin!(self.receiver.recv()));
        std::future::poll_fn(|context| {
            if stopped.as_mut().poll(context).is_ready() {
                return Poll::Ready(Err(ServiceError::Cancelled));
            }
            work.as_mut().poll(context).map(Ok)
        })
        .await
    }
}

/// Every job that has not ended, and everyone who listens.
#[derive(Default)]
pub(crate) struct Jobs {
    last: AtomicU64,
    running: Mutex<HashMap<JobId, Stop>>,
    listeners: Mutex<Vec<async_channel::Sender<Event>>>,
}

impl Jobs {
    /// Registers a new job.
    pub fn start(&self) -> (JobId, Stop) {
        let job = JobId(self.last.fetch_add(1, Ordering::Relaxed) + 1);
        let stop = Stop::default();
        lock(&self.running).insert(job, stop.clone());
        (job, stop)
    }

    pub fn listen(&self) -> EventStream {
        let (sender, stream) = EventStream::channel();
        lock(&self.listeners).push(sender);
        stream
    }

    pub fn emit(&self, job: JobId, kind: EventKind) {
        let event = Event { job, kind };
        // Sending to an unbounded channel fails only if nobody listens any more.
        lock(&self.listeners).retain(|l| l.try_send(event.clone()).is_ok());
    }

    /// Asks a job to stop. Does nothing if it has ended.
    pub fn cancel(&self, job: JobId) {
        if let Some(stop) = lock(&self.running).get(&job) {
            stop.set();
        }
    }

    /// Asks every job to stop.
    pub fn cancel_all(&self) {
        lock(&self.running).values().for_each(Stop::set);
    }

    pub fn is_running(&self, job: JobId) -> bool {
        lock(&self.running).contains_key(&job)
    }

    /// Ends a job with exactly one last event.
    pub fn end(&self, job: JobId, outcome: Outcome) {
        if lock(&self.running).remove(&job).is_some() {
            self.emit(
                job,
                match outcome {
                    Ok(summary) => EventKind::Finished { summary },
                    Err(error) => EventKind::Failed(error),
                },
            );
        }
    }

    /// Does a job's work and ends it, also if the work panics (CNC-6).
    pub fn run(&self, job: JobId, work: impl FnOnce() -> Result<Progress, ServiceError>) {
        // A panic can only interrupt locks taken through `lock`, which is safe.
        match catch_unwind(AssertUnwindSafe(work)) {
            Ok(Ok(Progress::HandedOver)) => {}
            Ok(Ok(Progress::Done)) => self.end(job, Ok(None)),
            Ok(Err(error)) => self.end(job, Err(error)),
            Err(_) => self.end(job, Err(panicked())),
        }
    }
}

/// The panic's own text may quote user data, so it stays out (SEC-2).
pub(crate) fn panicked() -> ServiceError {
    ServiceError::Internal("A background task stopped unexpectedly.".into())
}
