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
    DbError { stage, kind, code: Some(error.code.to_string()), message: error.message }
}
