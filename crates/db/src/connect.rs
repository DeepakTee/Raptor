use std::{fmt, path::PathBuf, time::Duration};

use secrecy::SecretString;
use serde::{Deserialize, Serialize};

/// A host name or address, and a port.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HostPort {
    /// A name, an IPv4 address, or an IPv6 address without brackets.
    pub host: String,
    /// The TCP port.
    pub port: u16,
}

/// How to protect the connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TlsMode {
    /// Encrypted, with the certificate and host name checked.
    #[default]
    Verify,
    /// Encrypted, but anyone could be at the other end.
    RequireUnverified,
    /// Not encrypted.
    Off,
}

/// TLS settings. A connection never falls back to a weaker mode.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsSettings {
    /// How to protect the connection.
    pub mode: TlsMode,
    /// A certificate authority to trust, in addition to the public ones.
    pub ca_file: Option<PathBuf>,
}

/// What an engine needs to log in. The address comes from the [`Route`](crate::Route).
#[derive(Clone)]
pub struct ConnectSpec {
    /// The database user.
    pub user: String,
    /// The password, if there is one.
    pub password: Option<SecretString>,
    /// The database to log in to, for an engine whose sessions see only one.
    pub database: Option<String>,
    /// The schema to start in.
    pub default_schema: Option<String>,
    /// How to protect the connection.
    pub tls: TlsSettings,
    /// Ask the server to refuse writes in this session.
    pub read_only: bool,
    /// The session's time zone. The server's own, if not set.
    pub time_zone: Option<String>,
    /// How long to wait for the connection and login.
    pub timeout: Duration,
}

impl fmt::Debug for ConnectSpec {
    /// Leaves out the user and schema, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectSpec")
            .field("tls", &self.tls.mode)
            .field("read_only", &self.read_only)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_hides_everything_private() {
        let spec = ConnectSpec {
            user: "MARKER-user".into(),
            password: Some("MARKER-password".into()),
            database: Some("MARKER-database".into()),
            default_schema: Some("MARKER-schema".into()),
            tls: TlsSettings { mode: TlsMode::Verify, ca_file: Some("MARKER-path".into()) },
            read_only: true,
            time_zone: Some("MARKER-zone".into()),
            timeout: Duration::from_secs(10),
        };
        assert!(!format!("{spec:?}").contains("MARKER"));
    }

    #[test]
    fn verification_is_the_default() {
        assert_eq!(TlsSettings::default().mode, TlsMode::Verify);
    }
}
