//! Job ids, cancellation and the event streams.

use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use raptor_db::RunSummary;

use crate::{Event, EventKind, EventStream, JobId, ServiceError};

/// Locks a mutex whose data a panic elsewhere cannot leave half changed.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a job ends.
pub(crate) type Outcome = Result<Option<RunSummary>, ServiceError>;

/// Tells a job that nobody wants its answer any more.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn set(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Acquire)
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
    pub fn run(&self, job: JobId, work: impl FnOnce() -> Outcome) {
        // A panic can only interrupt locks taken through `lock`, which is safe.
        let outcome = catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
            // The panic's own text may quote user data, so it stays out (SEC-2).
            Err(ServiceError::Internal("A background task stopped unexpectedly.".into()))
        });
        self.end(job, outcome);
    }
}
