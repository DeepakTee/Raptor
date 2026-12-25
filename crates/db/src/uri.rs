use std::{fmt, time::Duration};

use secrecy::{ExposeSecret, SecretString};

use crate::{HostPort, TlsMode};

/// What a connection URI says. Fills in a connection form.
#[derive(Clone)]
pub struct ConnectionUri {
    /// The server.
    pub server: HostPort,
    /// The schema to start in.
    pub schema: Option<String>,
    /// The database user.
    pub user: Option<String>,
    /// The password. Move it to the Keychain, and never show it.
    pub password: Option<SecretString>,
    /// How to protect the connection, if the URI says so.
    pub tls: Option<TlsMode>,
    /// How long to wait for the connection.
    pub timeout: Option<Duration>,
    /// The session's time zone.
    pub time_zone: Option<String>,
    /// Names of parameters that have no effect here.
    pub ignored: Vec<String>,
    /// Plain sentences on where the result differs from what the URI asks for.
    pub notices: Vec<String>,
}

impl ConnectionUri {
    /// Only an address.
    pub fn new(server: HostPort) -> Self {
        Self {
            server,
            schema: None,
            user: None,
            password: None,
            tls: None,
            timeout: None,
            time_zone: None,
            ignored: Vec::new(),
            notices: Vec::new(),
        }
    }
}

impl fmt::Debug for ConnectionUri {
    /// Leaves out everything private (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionUri").field("tls", &self.tls).finish_non_exhaustive()
    }
}

impl PartialEq for ConnectionUri {
    fn eq(&self, other: &Self) -> bool {
        let text = |p: &Option<SecretString>| p.as_ref().map(|p| p.expose_secret().to_owned());
        self.server == other.server
            && self.schema == other.schema
            && self.user == other.user
            && text(&self.password) == text(&other.password)
            && self.tls == other.tls
            && self.timeout == other.timeout
            && self.time_zone == other.time_zone
            && self.ignored == other.ignored
            && self.notices == other.notices
    }
}

/// Why a URI cannot be used, in one plain sentence. It never quotes the URI: with
/// a badly written one, any part could be the password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UriError(pub String);

impl fmt::Display for UriError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UriError {}
