use std::{fmt, time::Duration};

use secrecy::{ExposeSecret, SecretString};

use crate::{HostPort, TlsMode};

/// What a connection URI says. Fills in a connection form.
#[derive(Clone)]
pub struct ConnectionUri {
    /// The server.
    pub server: HostPort,
    /// The database on the server, for engines whose sessions see only one.
    pub database: Option<String>,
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
            database: None,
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
            && self.database == other.database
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

pub(crate) fn fail<T>(text: &str) -> Result<T, UriError> {
    Err(UriError(text.into()))
}

/// Reads `host:port`.
pub(crate) fn read_server(text: &str, usual_port: u16) -> Result<HostPort, UriError> {
    if text.contains(',') {
        return fail("URIs with several hosts are not supported. Give the address of one server.");
    }
    if text.contains(['(', ')', '=']) {
        return fail("Write the server as host:port, without parentheses.");
    }
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let Some((host, after)) = rest.split_once(']') else {
            return fail("The IPv6 address has no closing bracket.");
        };
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return fail("The address in brackets is not an IPv6 address.");
        }
        let port = match after {
            "" => None,
            _ => match after.strip_prefix(':') {
                Some(port) => Some(port),
                None => return fail("Write the server as host:port."),
            },
        };
        (host.to_owned(), port)
    } else {
        let (host, port) = text.split_once(':').map_or((text, None), |(h, p)| (h, Some(p)));
        if port.is_some_and(|p| p.contains(':')) {
            let text = format!("Put brackets around an IPv6 address, as in [::1]:{usual_port}.");
            return Err(UriError(text));
        }
        (decode(host)?, port)
    };
    let port = match port {
        None | Some("") => usual_port,
        Some(port) => match port.parse() {
            Ok(port) if port > 0 => port,
            _ => return fail("The port is not a number from 1 to 65535."),
        },
    };
    // The drivers connect to this Mac if no host is given.
    let host = if host.is_empty() { "localhost".to_owned() } else { host };
    if host.contains(|c: char| c.is_whitespace() || c.is_control() || "/?#@[]".contains(c)) {
        return fail("The host name contains characters that no host name has.");
    }
    Ok(HostPort { host, port })
}

/// Whether a host is this Mac.
pub(crate) fn is_local(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub(crate) fn decode(text: &str) -> Result<String, UriError> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        rest = after;
        if *first != b'%' {
            bytes.push(*first);
            continue;
        }
        let digit = |at: usize| after.get(at).and_then(|&b| (b as char).to_digit(16));
        let (Some(high), Some(low)) = (digit(0), digit(1)) else {
            return fail("A % is not followed by two hexadecimal digits. Write a plain % as %25.");
        };
        bytes.push((high * 16 + low) as u8);
        rest = &after[2..];
    }
    String::from_utf8(bytes).or_else(|_| fail("The URI contains characters that are not UTF-8."))
}

pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether a URI starts with one of these, in any case.
pub(crate) fn starts_with_any(uri: &str, schemes: &[&str]) -> bool {
    let uri = uri.trim_start();
    let starts = |scheme: &str| {
        uri.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    };
    schemes.iter().any(|scheme| starts(scheme))
}
