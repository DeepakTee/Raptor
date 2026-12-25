//! Background threads for work that never waits on a server.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    thread,
};

use crate::{ServiceError, jobs::panicked};

type Work = Box<dyn FnOnce() + Send>;

/// A few threads that take work in order. They end when the pool is dropped and
/// the work already queued is done.
pub(crate) struct Pool(async_channel::Sender<Work>);

impl Pool {
    pub fn new(name: &str, threads: usize) -> Self {
        let (sender, queue) = async_channel::unbounded::<Work>();
        for _ in 0..threads {
            let queue = queue.clone();
            let started = thread::Builder::new().name(name.into()).spawn(move || {
                while let Ok(work) = queue.recv_blocking() {
                    // A thread must outlive the work, whatever happens in it.
                    let _ = catch_unwind(AssertUnwindSafe(work));
                }
            });
            // Without any thread nothing works, and this runs only at launch.
            started.expect("the system can start a thread");
        }
        Self(sender)
    }

    /// Queues work.
    pub fn spawn(&self, work: impl FnOnce() + Send + 'static) {
        // Only fails once every thread has ended, which they do after the pool.
        let _ = self.0.try_send(Box::new(work));
    }

    /// Queues work and waits for its result without blocking the caller.
    pub async fn wait<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ServiceError> {
        let (sender, result) = async_channel::bounded(1);
        self.spawn(move || {
            let _ = sender.try_send(work());
        });
        result.recv().await.map_err(|_| panicked())
    }
}
