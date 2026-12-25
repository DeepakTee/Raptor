//! Background threads for work that never waits on a server.

use std::thread;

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
                    work();
                }
            });
            // Without any thread nothing works, and this runs only at launch.
            started.expect("the system can start a thread");
        }
        Self(sender)
    }

    /// Queues work. `work` must not panic: see [`Jobs::run`](crate::jobs::Jobs::run).
    pub fn spawn(&self, work: impl FnOnce() + Send + 'static) {
        // Only fails once every thread has ended, which they do after the pool.
        let _ = self.0.try_send(Box::new(work));
    }
}
