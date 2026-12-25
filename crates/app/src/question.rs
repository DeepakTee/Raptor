//! What the service asks the user while it connects.

use std::fmt;

use raptor_db::secrecy::{ExposeSecret, SecretString};
use raptor_store::SecretKind;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A password on its way between a front end and the service. Hides itself when
/// printed and clears its memory (SEC-1). Serializing it writes the plain text,
/// so never serialize a command into a log.
#[derive(Clone)]
pub struct Secret(pub(crate) SecretString);

impl Secret {
    /// The plain text. Do not keep a copy.
    pub fn expose(&self) -> &str {
        self.0.expose_secret()
    }
}

impl From<String> for Secret {
    fn from(text: String) -> Self {
        Self(text.into())
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Self(text.into())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        self.expose() == other.expose()
    }
}

impl Eq for Secret {}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.expose())
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

/// Something only the user can decide or knows. The job waits for the answer.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Question {
    /// An SSH server is not known yet. Is this its key?
    HostKey {
        /// Names the server, in a sentence.
        message: String,
        /// The key's fingerprint, to compare.
        fingerprint: String,
    },
    /// A secret is needed and none is saved.
    Secret(SecretKind),
    /// All open results together reach the memory limit. Go on and use more?
    /// Closing results helps too. `Refuse` stops the statement (RES-2).
    ResultsFull {
        /// What they take now.
        bytes: u64,
    },
}

impl fmt::Debug for Question {
    /// Leaves out the host, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HostKey { .. } => f.write_str("HostKey"),
            Self::Secret(kind) => f.debug_tuple("Secret").field(kind).finish(),
            Self::ResultsFull { .. } => f.write_str("ResultsFull"),
        }
    }
}

/// What the user said. Only a person may give it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    /// Yes, trust this SSH server from now on.
    TrustHost,
    /// The secret.
    Secret {
        /// What the user typed. May be empty.
        secret: Secret,
        /// Save it in the Keychain, once it has worked.
        remember: bool,
    },
    /// Yes, use more memory.
    Continue,
    /// No. The job ends as cancelled.
    Refuse,
}
