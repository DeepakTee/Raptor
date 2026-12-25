//! Files, profiles, catalog cache and Keychain.
//!
//! Everything here blocks, so call it from a background thread.

mod autosave;
mod cache;
mod document;
mod favorites;
mod files;
mod history;
mod instance;
mod log;
mod paths;
mod profiles;
mod recent;
mod scratch;
mod secrets;
mod session;
mod settings;

pub use autosave::Autosave;
pub use cache::{CacheStore, CachedCatalog, CatalogSource};
pub use document::{
    Document, How, LineEnding, OpenError, Replaces, SaveError, Stamp, TextFormat, same_file, save,
};
pub use favorites::{Favorite, FavoriteStore};
pub use files::export;
pub use history::{HistoryStore, PastEnd, PastRun};
pub use instance::Instance;
pub use log::{Field, Log, record_crashes};
pub use paths::Folders;
pub use profiles::{Profile, ProfileStore, SshJump, SshLogin, SshProfile, TlsChoice, TlsProfile};
pub use recent::RecentStore;
pub use scratch::{Backup, ClosedScratch, ScratchStore};
pub use secrets::{Keychain, MemorySecrets, SecretError, SecretKind, SecretStore};
pub use session::{SessionState, SessionStore, TabState, WindowPlace};
pub use settings::{Settings, SettingsStore, ThemeFile};
// Re-exported so callers build secrets with the same type (SEC-1).
pub use secrecy;

use std::{fmt, io};

/// Why reading or writing one of our files failed. The texts hold no user data.
#[derive(Debug)]
pub enum StoreError {
    /// The operating system refused.
    Io(io::Error),
    /// The file exists and makes no sense. It is left as it is.
    Damaged(String),
    /// A newer version of the app wrote it. It is left as it is.
    TooNew,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "A file cannot be read or written: {}", error.kind()),
            Self::Damaged(what) => f.write_str(what),
            Self::TooNew => f.write_str("A newer version of the app wrote this file."),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
