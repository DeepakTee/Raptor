use crate::{Event, JobId, Request};

/// The one entry point for every front end (ARC-3).
pub trait Service: Send + Sync {
    /// Starts a job and returns at once. Everything else arrives as events,
    /// including a refusal.
    fn submit(&self, request: Request) -> JobId;

    /// A new stream of every event from now on. Each caller gets its own copy.
    fn events(&self) -> EventStream;
}

/// Events in the order they happened. Works with any async runtime, or none.
#[derive(Debug)]
pub struct EventStream(async_channel::Receiver<Event>);

impl EventStream {
    /// A stream, and the sender that feeds it.
    pub fn channel() -> (async_channel::Sender<Event>, Self) {
        let (sender, receiver) = async_channel::unbounded();
        (sender, Self(receiver))
    }

    /// Waits for the next event. `None` once the service has shut down.
    pub async fn next(&self) -> Option<Event> {
        self.0.recv().await.ok()
    }

    /// Blocks the thread until the next event. Never call it on a main thread.
    pub fn next_blocking(&self) -> Option<Event> {
        self.0.recv_blocking().ok()
    }

    /// The next event if there is one now, for applying many at once (CNC-5).
    pub fn try_next(&self) -> Option<Event> {
        self.0.try_recv().ok()
    }
}
