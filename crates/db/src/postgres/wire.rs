//! Speaks the server's protocol, version 3, which every server since 7.4 knows.
//!
//! The usual driver hides what a text result's columns are and whether a
//! transaction is open. Both matter here, so this uses only its protocol crate.

use std::{io, time::Duration};

use bytes::BytesMut;
use fallible_iterator::FallibleIterator;
use postgres_protocol::{
    authentication::{
        md5_hash,
        sasl::{ChannelBinding, SCRAM_SHA_256, ScramSha256},
    },
    message::{
        backend::{ErrorFields, Message},
        frontend,
    },
};
use secrecy::{ExposeSecret, SecretString};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
};

use super::tls;
use crate::{Route, TlsMode, TlsSettings};

/// Notices a server that is gone, and keeps firewalls from forgetting us.
const KEEPALIVE: Duration = Duration::from_secs(30);

/// What can go wrong on the way to the server and back.
#[derive(Debug)]
pub(super) enum WireError {
    Io(io::Error),
    /// The server has said no.
    Server(Box<ServerMessage>),
    /// The server offers no encryption, and the profile needs it.
    NoTls,
    /// Encryption could not be set up.
    Tls(io::Error),
    /// The server wants the password as readable text on an open line.
    ReadablePassword,
    /// The server wants a way to log in that is not supported.
    UnknownLogin,
    /// Not what a PostgreSQL server says.
    Unexpected,
}

impl From<io::Error> for WireError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// An error or a notice.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct ServerMessage {
    /// Such as `ERROR` or `WARNING`, in the server's language before 9.6.
    pub severity: String,
    pub code: String,
    pub message: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
    /// Counted in characters, from 1.
    pub position: Option<usize>,
}

impl std::fmt::Debug for ServerMessage {
    /// Leaves out the texts, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerMessage").field("code", &self.code).finish_non_exhaustive()
    }
}

impl ServerMessage {
    pub fn read(mut fields: ErrorFields<'_>) -> io::Result<Self> {
        let mut found = Self::default();
        while let Some(field) = fields.next()? {
            // Before login the server may write in any encoding.
            let text = || String::from_utf8_lossy(field.value_bytes()).into_owned();
            match field.type_() {
                // `V` is never translated, and comes after `S`.
                b'S' | b'V' => found.severity = text(),
                b'C' => found.code = text(),
                b'M' => found.message = text(),
                b'D' => found.detail = Some(text()),
                b'H' => found.hint = Some(text()),
                b'P' => found.position = text().parse().ok(),
                _ => {}
            }
        }
        Ok(found)
    }
}

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

/// Names a session, for cancelling what it runs.
#[derive(Clone, Copy)]
pub(super) struct CancelKey {
    pub process: i32,
    secret: i32,
}

/// An open connection.
pub(super) struct Wire {
    stream: Box<dyn Stream>,
    input: BytesMut,
    pub encrypted: bool,
    /// What the server has said last about the transaction.
    status: u8,
}

impl Wire {
    /// Connects, and sets up encryption unless it is off. Never falls back.
    pub async fn open(route: &Route, settings: &TlsSettings) -> Result<Self, WireError> {
        let mut tcp = TcpStream::connect((route.dial.host.as_str(), route.dial.port)).await?;
        tcp.set_nodelay(true)?;
        let keepalive = socket2::TcpKeepalive::new().with_time(KEEPALIVE);
        socket2::SockRef::from(&tcp).set_tcp_keepalive(&keepalive)?;
        if settings.mode == TlsMode::Off {
            return Ok(Self {
                stream: Box::new(tcp),
                input: BytesMut::new(),
                encrypted: false,
                status: b'I',
            });
        }
        let mut request = BytesMut::new();
        frontend::ssl_request(&mut request);
        tcp.write_all(&request).await?;
        // Exactly one byte: anything sent along with it in the open must go to
        // the TLS library, which refuses it, and never count as an answer.
        match tcp.read_u8().await? {
            b'S' => {}
            b'N' => return Err(WireError::NoTls),
            _ => return Err(WireError::Unexpected),
        }
        // Through a tunnel, `dial` is this Mac (CON-2).
        let stream = tls::wrap(tcp, &route.verify_host, settings).await.map_err(WireError::Tls)?;
        Ok(Self { stream: Box::new(stream), input: BytesMut::new(), encrypted: true, status: b'I' })
    }

    /// Whether a transaction is open that only waits to be rolled back.
    pub fn transaction_failed(&self) -> bool {
        self.status == b'E'
    }

    /// Sends what `write` puts into the buffer.
    pub async fn send(
        &mut self,
        write: impl FnOnce(&mut BytesMut) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut output = BytesMut::new();
        write(&mut output)?;
        self.stream.write_all(&output).await?;
        self.stream.flush().await
    }

    /// The next message. Nothing is lost if this is stopped halfway.
    pub async fn next(&mut self) -> io::Result<Message> {
        loop {
            if let Some(message) = Message::parse(&mut self.input)? {
                if let Message::ReadyForQuery(body) = &message {
                    self.status = body.status();
                }
                return Ok(message);
            }
            if self.stream.read_buf(&mut self.input).await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
    }

    /// Logs in. Returns what names this session.
    pub async fn log_in(
        &mut self,
        user: &str,
        password: Option<&SecretString>,
        database: &str,
    ) -> Result<CancelKey, WireError> {
        // Nothing else belongs here: poolers refuse settings they do not know.
        let parameters = [
            ("user", user),
            ("database", database),
            ("client_encoding", "UTF8"),
            ("application_name", "Raptor"),
        ];
        self.send(|out| frontend::startup_message(parameters, out)).await?;
        let password = password.map(|p| p.expose_secret().as_bytes()).unwrap_or_default();
        let mut scram = None;
        let mut key = CancelKey { process: 0, secret: 0 };
        loop {
            match self.next().await? {
                Message::AuthenticationOk => {
                    // A server that skips its own proof may be somebody else.
                    if scram.is_some() {
                        return Err(WireError::Unexpected);
                    }
                }
                Message::AuthenticationCleartextPassword => {
                    if !self.encrypted {
                        return Err(WireError::ReadablePassword);
                    }
                    self.send(|out| frontend::password_message(password, out)).await?;
                }
                Message::AuthenticationMd5Password(body) => {
                    let hash = md5_hash(user.as_bytes(), password, body.salt());
                    self.send(|out| frontend::password_message(hash.as_bytes(), out)).await?;
                }
                Message::AuthenticationSasl(body) => {
                    if !body.mechanisms().any(|name| Ok(name == SCRAM_SHA_256))? {
                        return Err(WireError::UnknownLogin);
                    }
                    let state = ScramSha256::new(password, ChannelBinding::unsupported());
                    let first = state.message().to_vec();
                    self.send(|out| frontend::sasl_initial_response(SCRAM_SHA_256, &first, out))
                        .await?;
                    scram = Some(state);
                }
                Message::AuthenticationSaslContinue(body) => {
                    let state = scram.as_mut().ok_or(WireError::Unexpected)?;
                    state.update(body.data())?;
                    let answer = state.message().to_vec();
                    self.send(|out| frontend::sasl_response(&answer, out)).await?;
                }
                Message::AuthenticationSaslFinal(body) => {
                    let mut state = scram.take().ok_or(WireError::Unexpected)?;
                    state.finish(body.data())?;
                }
                Message::AuthenticationGss
                | Message::AuthenticationKerberosV5
                | Message::AuthenticationScmCredential
                | Message::AuthenticationSspi => return Err(WireError::UnknownLogin),
                Message::BackendKeyData(body) => {
                    key = CancelKey { process: body.process_id(), secret: body.secret_key() };
                }
                Message::ErrorResponse(body) => {
                    let message = ServerMessage::read(body.fields())?;
                    return Err(WireError::Server(Box::new(message)));
                }
                Message::ReadyForQuery(_) => return Ok(key),
                Message::ParameterStatus(_) | Message::NoticeResponse(_) => {}
                _ => return Err(WireError::Unexpected),
            }
        }
    }

    /// Asks the server to stop what a session runs. Needs a connection of its
    /// own, which the server closes once it has passed the request on.
    pub async fn cancel(mut self, key: CancelKey) -> io::Result<()> {
        self.send(|out| {
            frontend::cancel_request(key.process, key.secret, out);
            Ok(())
        })
        .await?;
        let mut rest = [0; 16];
        // Some servers close without the goodbye that TLS expects.
        while self.stream.read(&mut rest).await.unwrap_or(0) > 0 {}
        Ok(())
    }

    /// Says goodbye.
    pub async fn close(mut self) {
        let goodbye = self.send(|out| {
            frontend::terminate(out);
            Ok(())
        });
        // The server notices a closed connection anyway.
        let _ = goodbye.await;
        let _ = self.stream.shutdown().await;
    }
}
