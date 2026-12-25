use std::{
    fmt,
    future::Future,
    pin::Pin,
    sync::LazyLock,
    task::{Context, Poll},
    time::Duration,
};

use tokio::{runtime::Runtime, task::JoinHandle};

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("raptor-db")
        .enable_all()
        .build()
        .expect("the system can start two threads")
});

/// Runs work on this crate's two threads. Everything async in this crate must be
/// called from work started here, so that callers need no Tokio of their own.
///
/// The work goes on if the [`Task`] is dropped.
pub fn spawn<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> Task<T> {
    Task(RUNTIME.spawn(work))
}

/// Runs work and blocks until it is done. Never call it on a main thread or from
/// work started with [`spawn`].
pub fn block_on<T>(work: impl Future<Output = T>) -> T {
    RUNTIME.block_on(work)
}

/// Waits.
pub async fn sleep(time: Duration) {
    tokio::time::sleep(time).await;
}

/// Gives up on work that takes too long. `None` if it did.
pub async fn timeout<T>(time: Duration, work: impl Future<Output = T>) -> Option<T> {
    tokio::time::timeout(time, work).await.ok()
}

/// Work that is running. Awaiting it works in any async runtime.
#[derive(Debug)]
pub struct Task<T>(JoinHandle<T>);

impl<T> Task<T> {
    /// Stops the work where it next waits.
    pub fn stop(&self) {
        self.0.abort();
    }
}

impl<T> Future for Task<T> {
    type Output = Result<T, Stopped>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0).poll(context).map(|result| result.map_err(|_| Stopped))
    }
}

/// The work panicked or was stopped, so there is no result. Holds no details,
/// which could quote user data (SEC-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("A background task stopped unexpectedly.")
    }
}

impl std::error::Error for Stopped {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_runs_and_a_panic_stays_inside() {
        assert_eq!(pollster::block_on(spawn(async { 7 })), Ok(7));
        assert_eq!(
            pollster::block_on(spawn(async { panic!("on purpose") })),
            Err::<(), _>(Stopped)
        );
        let endless = spawn(std::future::pending::<()>());
        endless.stop();
        assert_eq!(block_on(endless), Err(Stopped));
        assert_eq!(block_on(timeout(Duration::from_millis(5), sleep(Duration::MAX))), None);
    }
}
