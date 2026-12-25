//! Turns what the server and the network say into our errors, with the step that
//! failed.

use std::io;

use super::wire::{ServerMessage, WireError};
use crate::{DbError, ErrorKind, Stage};

/// The statement was cancelled, also by `statement_timeout`.
const QUERY_CANCELED: &str = "57014";
/// The server says goodbye: shutdown, a crash, a dropped database, or idle for
/// too long.
const CONNECTION_GONE: [&str; 6] = ["57P01", "57P02", "57P04", "57P05", "25P03", "25P04"];

/// An error while connecting or logging in.
pub(super) fn connecting(error: WireError) -> DbError {
    let reach = |text: &str| DbError::new(Stage::DatabaseReach, text);
    let login = |text: &str| DbError::new(Stage::DatabaseLogin, text);
    match error {
        WireError::Server(message) => server(Stage::DatabaseLogin, *message),
        WireError::NoTls => {
            reach("The server does not offer an encrypted connection, and this profile needs one.")
                .with_kind(ErrorKind::TlsRefused)
        }
        WireError::Tls(error) => reach(&encryption(&error)).with_kind(ErrorKind::TlsRefused),
        WireError::ReadablePassword => login(
            "The server asks for the password as readable text, and the connection is not \
             encrypted. Turn on TLS to log in this way.",
        ),
        WireError::UnknownLogin => {
            login("The server asks for a way to log in that is not supported.")
        }
        WireError::Unexpected => reach("The server does not answer like a PostgreSQL server."),
        // The protocol crate reports an answer that it cannot read this way.
        WireError::Io(error)
            if matches!(error.kind(), io::ErrorKind::InvalidInput | io::ErrorKind::Other)
                && error.raw_os_error().is_none()
                && !error.to_string().contains("lookup") =>
        {
            reach("The server does not answer like a PostgreSQL server.")
        }
        WireError::Io(error) => reach(&unreachable(&error)),
    }
}

fn unreachable(error: &io::Error) -> String {
    use io::ErrorKind::*;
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

/// Before connecting, because the later error does not say which file.
pub(super) fn no_authority() -> DbError {
    DbError::new(Stage::DatabaseReach, "The CA file does not exist or cannot be read.")
        .with_kind(ErrorKind::TlsRefused)
}

/// Explains why encryption failed, from the TLS library's text.
fn encryption(error: &io::Error) -> String {
    let text = error.to_string();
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
    } else if has("HandshakeFailure") || has("ProtocolVersion") {
        // PostgreSQL before 9.3 knows none of the ciphers that are safe today.
        "The server only knows outdated encryption, which is not supported. PostgreSQL before \
         9.3 has no other. Connect through SSH with TLS off instead."
            .into()
    } else {
        "An encrypted connection could not be set up.".into()
    }
}

/// The network failed while a statement ran.
pub(super) fn lost() -> DbError {
    DbError::new(Stage::Statement, "The connection to the server was lost.")
        .with_kind(ErrorKind::ConnectionLost)
}

/// The server refused a statement. `text` is the statement.
pub(super) fn running(message: ServerMessage, text: &str) -> DbError {
    let place = message.position.and_then(|at| position(at, text));
    DbError { position: place, ..server(Stage::Statement, message) }
}

fn server(stage: Stage, message: ServerMessage) -> DbError {
    let kind = match &*message.code {
        QUERY_CANCELED => ErrorKind::Cancelled,
        code if CONNECTION_GONE.contains(&code) => ErrorKind::ConnectionLost,
        _ => ErrorKind::Other,
    };
    let mut text = message.message;
    for (title, more) in [("Detail", message.detail), ("Hint", message.hint)] {
        if let Some(more) = more {
            text.push_str(&format!("\n{title}: {more}"));
        }
    }
    // Our own messages have no code.
    let code = Some(message.code).filter(|code| !code.is_empty());
    DbError { code, ..DbError::new(stage, text) }.with_kind(kind)
}

/// Turns the server's place, in characters from 1, into bytes from 0.
fn position(at: usize, text: &str) -> Option<usize> {
    let at = at.checked_sub(1)?;
    let ends = std::iter::once(text.len());
    text.char_indices().map(|(byte, _)| byte).chain(ends).nth(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(code: &str) -> ServerMessage {
        ServerMessage { code: code.into(), message: "Nein".into(), ..ServerMessage::default() }
    }

    #[test]
    fn an_errors_place_counts_characters_not_bytes() {
        assert_eq!(position(1, "SELEC 1"), Some(0));
        assert_eq!(position(13, "SELECT 'ü😀' FORM"), Some(16));
        assert_eq!(position(9, "SELECT 1"), Some(8), "just past the end");
        assert_eq!(position(10, "SELECT 1"), None);
        assert_eq!(position(0, "SELECT 1"), None);
    }

    #[test]
    fn the_app_hears_what_it_must_react_to() {
        let kind = |code| running(message(code), "").kind;
        assert_eq!(kind("57014"), ErrorKind::Cancelled);
        assert_eq!(kind("57P01"), ErrorKind::ConnectionLost);
        assert_eq!(kind("42P01"), ErrorKind::Other);
    }

    #[test]
    fn details_and_hints_are_kept() {
        let hint = Some("Try again".into());
        let error = running(ServerMessage { hint, ..message("42703") }, "");
        assert_eq!(error.message, "Nein\nHint: Try again");
    }
}
