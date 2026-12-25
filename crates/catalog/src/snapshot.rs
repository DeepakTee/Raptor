use serde::{Deserialize, Serialize};

use crate::ServerSettings;

/// Grows by one with every published snapshot.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct CatalogVersion(pub u64);

/// Everything known about a server's schemas at one moment. Never changes.
///
/// The default is an empty catalog, which is what a tab without a connection uses.
#[derive(Clone, Debug, Default)]
pub struct CatalogSnapshot {
    version: CatalogVersion,
    settings: ServerSettings,
}

impl CatalogSnapshot {
    /// This snapshot's version.
    pub fn version(&self) -> CatalogVersion {
        self.version
    }

    /// The settings of the server it describes.
    pub fn settings(&self) -> &ServerSettings {
        &self.settings
    }
}
