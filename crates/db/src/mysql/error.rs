//! Turns the driver's errors into ours, with the step that failed.

use mysql_async::{DriverError, Error, IoError, ServerError};

use crate::{DbError, ErrorKind, Stage};

/// `KILL QUERY` stopped the statement.
const QUERY_INTERRUPTED: u16 = 1317;
/// `max_execution_time` or a lock wait ran out.
const EXECUTION_TIMEOUT: u16 = 3024;
/// The server says goodbye: shutdown, a killed connection, or idle for too long.
const CONNECTION_GONE: [u16; 4] = [1053, 1927, 3169, 4031];

/// An error while connecting or logging in.
pub(super) fn connecting(error: Error) -> DbError {
    let refused =
        |text: &str| DbError::new(Stage::DatabaseReach, text).with_kind(ErrorKind::TlsRefused);
    match error {
        Error::Server(error) => server(Stage::DatabaseLogin, error),
        Error::Driver(DriverError::NoClientSslFlagFromServer) => refused(
            "The server does not offer an encrypted connection, and this profile needs one.",
        ),
        Error::Driver(DriverError::CleartextPluginDisabled) => DbError::new(
            Stage::DatabaseLogin,
            "The server asks for the password as readable text. That is not supported.",
        ),
        Error::Driver(DriverError::UnknownAuthPlugin { .. }) => DbError::new(
            Stage::DatabaseLogin,
            "The server asks for a way to log in that is not supported. It also does so when the \
             user name does not exist.",
        ),
        Error::Driver(DriverError::ConnectionClosed) => {
            DbError::new(Stage::DatabaseReach, "The server closed the connection.")
        }
        Error::Io(IoError::Tls(error)) => refused(&certificate(&error.to_string())),
        // The TLS library's errors arrive wrapped in this kind.
        Error::Io(IoError::Io(error)) if error.kind() == std::io::ErrorKind::InvalidData => {
            refused(&certificate(&error.to_string()))
        }
        Error::Io(IoError::Io(error)) => DbError::new(Stage::DatabaseReach, unreachable(&error)),
        _ => DbError::new(Stage::DatabaseReach, "The server does not answer like a MySQL server."),
    }
}

fn unreachable(error: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match error.kind() {
        ConnectionRefused => "Nothing listens at this host and port.".into(),
        ConnectionReset | UnexpectedEof | BrokenPipe | ConnectionAborted => {
            "The server closed the connection.".into()
        }
        TimedOut => "The server did not answer in time.".into(),
        HostUnreachable | NetworkUnreachable | NetworkDown => "The host cannot be reached.".into(),
        // Looking up a name fails with a text only.
        _ if error.to_string().contains("lookup") => "There is no host with this name.".into(),
        kind => format!("The server cannot be reached: {kind}."),
    }
}

/// Before connecting, because the driver's own error does not say which file.
pub(super) fn no_authority() -> DbError {
    DbError::new(Stage::DatabaseReach, "The CA file does not exist or cannot be read.")
        .with_kind(ErrorKind::TlsRefused)
}

/// Explains what is wrong with a certificate, from the TLS library's text.
fn certificate(text: &str) -> String {
    let has = |part: &str| text.contains(part);
    if has("NotValidForName") || has("not valid for name") {
        "The server's certificate is for another host name.".into()
    } else if has("UnknownIssuer") {
        "The server's certificate is signed by an authority that is not known here. Choose its \
         CA file in the connection's TLS settings. Certificates in the Keychain are not used."
            .into()
    } else if has("Expired") || has("expired") {
        "The server's certificate has expired.".into()
    } else if has("NotValidYet") || has("not valid yet") {
        "The server's certificate is not valid yet.".into()
    } else if has("CaUsedAsEndEntity") {
        "The server uses an authority's certificate as its own, so it cannot be verified.".into()
    } else {
        "An encrypted connection could not be set up.".into()
    }
}

/// An error while running a statement.
pub(super) fn running(error: Error) -> DbError {
    let lost =
        |text: &str| DbError::new(Stage::Statement, text).with_kind(ErrorKind::ConnectionLost);
    match error {
        Error::Server(error) => server(Stage::Statement, error),
        // The driver has stopped halfway, and the server still waits for the file.
        Error::Driver(DriverError::LocalInfile(_)) => lost(
            "Loading files from this Mac (LOCAL INFILE) is not supported. The connection was closed.",
        ),
        Error::Driver(DriverError::PacketTooLarge) => {
            lost("The server sent more than it announced. The connection was closed.")
        }
        // Whatever it was, what the server sends next cannot be told apart.
        _ => lost("The connection to the server was lost."),
    }
}

fn server(stage: Stage, error: ServerError) -> DbError {
    let kind = match error.code {
        QUERY_INTERRUPTED => ErrorKind::Cancelled,
        EXECUTION_TIMEOUT => ErrorKind::TimedOut,
        code if CONNECTION_GONE.contains(&code) => ErrorKind::ConnectionLost,
        _ => ErrorKind::Other,
    };
    DbError { code: Some(error.code.to_string()), ..DbError::new(stage, error.message) }
        .with_kind(kind)
}

/// A syntax error, which says where it is.
const SYNTAX: &str = "1064";
/// The server quotes at most this many letters of the statement.
const QUOTED: usize = 80;

/// Where in the statement the error is, as a byte offset. The server names the
/// line, and quotes the text from there on.
pub(super) fn position(error: &DbError, text: &str) -> Option<usize> {
    if error.code.as_deref() != Some(SYNTAX) {
        return None;
    }
    let (rest, line) = error.message.rsplit_once("' at line ")?;
    let (_, near) = rest.split_once("near '")?;
    let line: usize = line.trim().parse().ok()?;
    let start = match line.checked_sub(1)? {
        0 => 0,
        breaks => text.match_indices('\n').nth(breaks - 1)?.0 + 1,
    };
    if near.is_empty() {
        return Some(text.trim_end().len());
    }
    let end = start + text[start..].find('\n').unwrap_or(text.len() - start);
    let found = if near.chars().count() < QUOTED {
        // It goes on to the end of the statement.
        text.strip_suffix(near).map(str::len)
    } else {
        text[start..].find(near).map(|at| start + at)
    };
    found.filter(|at| (start..=end).contains(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, near: &str, line: usize) -> Option<usize> {
        let message = format!("You have an error in your SQL syntax; near '{near}' at line {line}");
        let mut error = DbError::new(Stage::Statement, message);
        error.code = Some(SYNTAX.into());
        position(&error, text)
    }

    #[test]
    fn a_syntax_errors_place_is_found() {
        assert_eq!(find("SELEC 1", "SELEC 1", 1), Some(0));
        assert_eq!(find("SELECT 1 FORM t", "FORM t", 1), Some(9));
        assert_eq!(find("SELECT 'it''s'\nFORM t", "FORM t", 2), Some(15));
        // The same words twice: the quote goes on to the end.
        assert_eq!(find("SELECT a a a", "a", 1), Some(11));
        assert_eq!(find("SELECT * FROM", "", 1), Some(13));
        let long = format!("SELECT 1 FORM {}", "x".repeat(200));
        assert_eq!(find(&long, &long[9..89], 1), Some(9));
        // A wrong place is worse than none.
        assert_eq!(find("SELECT 1", "else", 1), None);
        assert_eq!(find("SELECT 1", "1", 7), None);
        let mut other = DbError::new(Stage::Statement, "near '1' at line 1");
        other.code = Some("1146".into());
        assert_eq!(position(&other, "SELECT 1"), None);
    }
}
