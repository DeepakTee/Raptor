use std::sync::{Arc, Mutex, PoisonError};

use arc_swap::ArcSwap;

use crate::{CatalogDelta, CatalogSnapshot};

/// The current snapshot. Readers copy a pointer and never wait (CNC-1).
#[derive(Debug, Default)]
pub struct Catalog {
    current: ArcSwap<CatalogSnapshot>,
    /// Held while building the next snapshot, so two writers cannot lose a delta.
    writer: Mutex<()>,
}

impl Catalog {
    /// Starts from an existing snapshot, such as one loaded from the disk cache.
    pub fn new(snapshot: CatalogSnapshot) -> Self {
        Self { current: ArcSwap::from_pointee(snapshot), writer: Mutex::new(()) }
    }

    /// The current snapshot. It stays valid and unchanged for as long as it is held.
    pub fn snapshot(&self) -> Arc<CatalogSnapshot> {
        self.current.load_full()
    }

    /// Builds the next snapshot and publishes it. Call it from a background thread.
    pub fn apply(&self, delta: CatalogDelta) -> Arc<CatalogSnapshot> {
        // The lock guards no data, so a panic in another writer left nothing broken.
        let _writing = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let next = Arc::new(self.current.load().apply(delta));
        self.current.store(next.clone());
        next
    }
}
