use std::fmt;

use serde::{Deserialize, Serialize};

/// The step that failed (API-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Stage {
    /// Reaching the SSH server, including the check of its host key.
    SshReach,
    /// Logging in to the SSH server.
    SshLogin,
    /// Reaching the database server, including TLS.
    DatabaseReach,
    /// Logging in to the database.
    DatabaseLogin,
    /// Running a statement or reading its result.
    Statement,
}

/// What kind of failure it was, where the app must react to it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorKind {
    /// Nothing special: show the message.
    #[default]
    Other,
    /// The user cancelled it.
    Cancelled,
    /// It took too long.
    TimedOut,
    /// The session is gone, and with it temporary tables, variables and any
    /// open transaction (CON-9).
    ConnectionLost,
    /// The profile requires TLS and the server did not provide it, or its
    /// certificate did not pass.
    TlsRefused,
    /// The SSH key file is locked. Ask for its passphrase.
    PassphraseNeeded,
    /// The SSH server is not known yet. The user may accept its key.
    HostKeyUnknown {
        /// The key's fingerprint, to show to the user.
        fingerprint: String,
    },
    /// A cancel was sent, and the server has not stopped the statement yet.
    /// Offer to close the connection (RUN-6).
    StillRunning,
    /// The SSH server's key differs from the known one. There is no way past it.
    HostKeyChanged,
}

/// A failure to connect or to run a statement.
///
/// `message` may contain values from the user's data. Show it, never log it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbError {
    /// The step that failed.
    pub stage: Stage,
    /// What kind of failure it was.
    pub kind: ErrorKind,
    /// The server's own error code, as text.
    pub code: Option<String>,
    /// The server's own text, or one plain sentence.
    pub message: String,
    /// Where in the statement it is, in bytes, if the server says so.
    #[serde(default)]
    pub position: Option<usize>,
}

impl DbError {
    /// An error with only a message.
    pub fn new(stage: Stage, message: impl Into<String>) -> Self {
        Self { stage, kind: ErrorKind::Other, code: None, message: message.into(), position: None }
    }

    /// Sets the kind.
    pub fn with_kind(mut self, kind: ErrorKind) -> Self {
        self.kind = kind;
        self
    }
}

impl fmt::Debug for DbError {
    /// Leaves out the message, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbError")
            .field("stage", &self.stage)
            .field("kind", &self.kind)
            .field("code", &self.code)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.code {
            Some(code) => write!(f, "{code}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for DbError {}
