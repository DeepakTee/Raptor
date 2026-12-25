//! A route through an SSH server. One tunnel serves every session of a profile.

mod config;
mod known_hosts;

use std::{
    borrow::Cow,
    collections::HashSet,
    fmt, io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, Weak},
    time::Duration,
};

use async_trait::async_trait;
use russh::{
    ChannelOpenFailure, ChannelStream, Disconnect, MethodKind,
    client::{self, AuthResult, KeyboardInteractiveAuthResponse, Msg},
    keys::{
        Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
        agent::{AgentIdentity, client::AgentClient},
        load_secret_key,
    },
};
use secrecy::{ExposeSecret, SecretString};
use tokio::{
    io::{AsyncRead, AsyncWrite, copy_bidirectional},
    net::{TcpListener, TcpStream},
    sync::{oneshot, watch},
};

pub use self::config::{SshConfig, SshHost};
use self::known_hosts::{KnownKeys, Verdict};
use crate::{DbError, ErrorKind, HostPort, Route, Stage, Transport, timeout};

const PORT: u16 = 22;
const KEEPALIVE: Duration = Duration::from_secs(15);

/// How to reach a database through an SSH server.
#[derive(Clone)]
pub struct SshSettings {
    /// The server, or a host from the SSH config.
    pub server: HostPort,
    /// The user there. Empty: the one from the SSH config, or this Mac's.
    pub user: String,
    /// How to log in, here and on the jump host.
    pub login: SshLogin,
    /// Another SSH server to go through first, and the user there.
    pub jump: Option<(HostPort, String)>,
    /// How long each step may take.
    pub timeout: Duration,
}

/// How to log in.
#[derive(Clone)]
pub enum SshLogin {
    /// With the keys that the SSH agent holds, then the one in the SSH config.
    Agent {
        /// What unlocks the key file from the SSH config.
        passphrase: Option<SecretString>,
    },
    /// With a private key, read from where it is.
    KeyFile {
        /// The file.
        path: PathBuf,
        /// What unlocks it.
        passphrase: Option<SecretString>,
    },
    /// With a password.
    Password(SecretString),
}

/// The user's SSH files.
#[derive(Clone, Debug, Default)]
pub struct SshFiles {
    /// Hosts whose keys are known. The first file gets new ones.
    pub known_hosts: Vec<PathBuf>,
    /// The SSH config.
    pub config: PathBuf,
    /// The SSH agent's socket.
    pub agent: Option<PathBuf>,
    /// What `~` stands for.
    pub home: PathBuf,
}

impl SshFiles {
    /// The files that `ssh` uses.
    pub fn of_user() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        Self {
            known_hosts: vec![home.join(".ssh/known_hosts"), "/etc/ssh/ssh_known_hosts".into()],
            config: home.join(".ssh/config"),
            agent: std::env::var_os("SSH_AUTH_SOCK").map(Into::into),
            home,
        }
    }
}

/// Opens and shares a tunnel. Keep one for each profile.
pub struct SshTunnel {
    settings: SshSettings,
    files: SshFiles,
    /// Fingerprints that the user has approved.
    approved: Mutex<HashSet<String>>,
    /// Locked while opening, so that two sessions cannot open two tunnels.
    open: tokio::sync::Mutex<Option<(HostPort, Weak<Tunnel>)>>,
    /// The same tunnel, to close it without waiting.
    current: Mutex<Weak<Tunnel>>,
}

/// An open tunnel. It closes when the last route through it is dropped.
struct Tunnel {
    port: u16,
    /// Says "close" when set to true, and also when dropped.
    closing: watch::Sender<bool>,
}

impl SshTunnel {
    /// Prepares a tunnel. Nothing happens until the first [`Transport::open`].
    pub fn new(settings: SshSettings, files: SshFiles) -> Self {
        Self {
            settings,
            files,
            approved: Mutex::default(),
            open: tokio::sync::Mutex::default(),
            current: Mutex::default(),
        }
    }

    /// Accepts an unknown server's key, after the user has seen its fingerprint.
    /// The next attempt to connect writes it to the known hosts.
    pub fn approve(&self, fingerprint: &str) {
        let mut approved = self.approved.lock().unwrap_or_else(PoisonError::into_inner);
        approved.insert(fingerprint.into());
    }

    async fn start(&self, target: &HostPort) -> Result<Arc<Tunnel>, DbError> {
        let (server, jump) = self.hops()?;
        let mut path = Vec::new();
        if let Some(jump) = &jump {
            path.push(self.log_in(jump, None).await?);
        }
        let last = self.log_in(&server, path.first()).await?;
        // The first session uses this channel. Opening one only to see whether it
        // works would count as a failed connection on the database server.
        let first = within(self.settings.timeout, Stage::DatabaseReach, async {
            let channel = channel(&last.handle, target).await;
            channel.map_err(|e| no_channel(e, target, Stage::DatabaseReach))
        })
        .await?;
        path.push(last);

        // Never another interface (CON-4), and never a Unix socket (CON-1).
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let bound = listener.and_then(|l| Ok((l.local_addr()?.port(), l)));
        let (port, listener) = bound.map_err(|_| {
            DbError::new(Stage::SshReach, "No local port is free for the SSH tunnel.")
        })?;
        let (closing, closed) = watch::channel(false);
        tokio::spawn(serve(listener, path, target.clone(), first, closed));
        Ok(Arc::new(Tunnel { port, closing }))
    }

    /// The servers to go through, with the SSH config applied.
    fn hops(&self) -> Result<(Hop, Option<Hop>), DbError> {
        let failed = |text: &str| DbError::new(Stage::SshReach, text);
        let config = SshConfig::read(&self.files.config, &self.files.home)
            .map_err(|_| failed("The SSH config file cannot be read."))?;
        let hop = |server: &HostPort, user: &str| {
            let host = config.host(&server.host);
            let user = Some(user.to_owned()).filter(|u| !u.is_empty()).or(host.user);
            let found = Hop {
                port: if server.port == PORT { host.port.unwrap_or(PORT) } else { server.port },
                host: host.host_name.unwrap_or_else(|| server.host.clone()),
                user: user.or_else(|| std::env::var("USER").ok()).unwrap_or_default(),
                identity_file: host.identity_file,
            };
            (found, host.proxy_jump)
        };
        let (server, configured) = hop(&self.settings.server, &self.settings.user);
        let jump = match (&self.settings.jump, configured) {
            (Some(jump), _) => Some(jump.clone()),
            (None, Some(text)) => Some(read_jump(&text)?),
            (None, None) => None,
        };
        let jump = jump.map(|(server, user)| hop(&server, &user));
        // A jump host's own jump host counts only if it was not reached already.
        if jump.as_ref().is_some_and(|j| j.1.is_some()) {
            return Err(failed(
                "Only one SSH jump host is supported, and the SSH config has more.",
            ));
        }
        Ok((server, jump.map(|j| j.0)))
    }

    /// Connects to an SSH server, checks its key, then logs in (CON-5).
    async fn log_in(&self, hop: &Hop, through: Option<&Hopped>) -> Result<Hopped, DbError> {
        let time = self.settings.timeout;
        let known =
            KnownKeys::read(&self.files.known_hosts, &hop.host, hop.port).map_err(|_| {
                DbError::new(Stage::SshReach, "The file with the known SSH hosts cannot be read.")
            })?;
        let mut preferred = russh::Preferred::DEFAULT;
        preferred.key = Cow::Owned(known.prefer(&preferred.key));
        let mut config = client::Config::default();
        config.preferred = preferred;
        config.keepalive_interval = Some(KEEPALIVE);
        config.nodelay = true;
        let config = Arc::new(config);
        let (alive, ended) = oneshot::channel();
        let approved = self.approved.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let handler = Handler {
            hop: hop.clone(),
            known,
            approved,
            learn: self.files.known_hosts.first().cloned(),
            _alive: alive,
        };
        let mut handle = within(time, Stage::SshReach, async {
            let stream: Box<dyn Stream> = match through {
                None => Box::new(dial(hop).await?),
                Some(jump) => {
                    let target = HostPort { host: hop.host.clone(), port: hop.port };
                    let channel = channel(&jump.handle, &target).await;
                    Box::new(channel.map_err(|e| no_channel(e, &target, Stage::SshReach))?)
                }
            };
            client::connect_stream(config, stream, handler).await.map_err(|problem| match problem {
                Problem::Key(error) => error,
                Problem::Ssh(error) => handshake(&error, hop),
            })
        })
        .await?;
        // Logging in may wait for the user, who must touch a security key or
        // answer the agent's question.
        let time = time.max(Duration::from_secs(60));
        within(time, Stage::SshLogin, self.authenticate(&mut handle, hop)).await?;
        Ok(Hopped { handle, ended })
    }

    async fn authenticate(&self, handle: &mut Handle, hop: &Hop) -> Result<(), DbError> {
        let failed = |text: &str| DbError::new(Stage::SshLogin, text);
        let agrees = match &self.settings.login {
            SshLogin::Password(password) => with_password(handle, hop, password).await?,
            SshLogin::KeyFile { path, passphrase } => {
                with_key(handle, hop, path, passphrase.as_ref()).await?
            }
            SshLogin::Agent { passphrase } => {
                let agent = with_agent(handle, hop, self.files.agent.as_deref()).await;
                match (&agent, &hop.identity_file) {
                    (Ok(true), _) | (_, None) => agent?,
                    (_, Some(path)) => with_key(handle, hop, path, passphrase.as_ref()).await?,
                }
            }
        };
        if agrees {
            return Ok(());
        }
        Err(failed(match &self.settings.login {
            SshLogin::Password(_) => "The SSH server did not accept the user name and password.",
            SshLogin::KeyFile { .. } => "The SSH server did not accept the user name and key.",
            SshLogin::Agent { .. } => {
                "The SSH server did not accept the user name or any key from the SSH agent."
            }
        }))
    }
}

#[async_trait]
impl Transport for SshTunnel {
    async fn open(&self, target: &HostPort) -> Result<Route, DbError> {
        let mut open = self.open.lock().await;
        let shared = open.as_ref().filter(|(to, _)| to == target).and_then(|(_, t)| t.upgrade());
        // A receiver is left for as long as the tunnel works.
        let works = |t: &Arc<Tunnel>| !t.closing.is_closed() && !*t.closing.borrow();
        let tunnel = match shared.filter(works) {
            Some(tunnel) => tunnel,
            None => {
                let tunnel = self.start(target).await?;
                *open = Some((target.clone(), Arc::downgrade(&tunnel)));
                *self.current.lock().unwrap_or_else(PoisonError::into_inner) =
                    Arc::downgrade(&tunnel);
                tunnel
            }
        };
        Ok(Route::tunnel(tunnel.port, target, tunnel))
    }

    fn close(&self) {
        let current = self.current.lock().unwrap_or_else(PoisonError::into_inner).upgrade();
        if let Some(tunnel) = current {
            tunnel.closing.send_replace(true);
        }
    }
}

impl fmt::Debug for SshTunnel {
    /// Leaves out hosts and users, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshTunnel").finish_non_exhaustive()
    }
}

/// An SSH server on the way, with the SSH config applied.
#[derive(Clone)]
struct Hop {
    host: String,
    port: u16,
    user: String,
    identity_file: Option<PathBuf>,
}

type Handle = client::Handle<Handler>;

/// An SSH server that we are logged in to.
struct Hopped {
    handle: Handle,
    /// Resolves when the SSH connection ends, for whatever reason.
    ended: oneshot::Receiver<()>,
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

enum Problem {
    Ssh(russh::Error),
    Key(DbError),
}

impl From<russh::Error> for Problem {
    fn from(error: russh::Error) -> Self {
        Self::Ssh(error)
    }
}

impl fmt::Debug for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ssh(_) => "Ssh",
            Self::Key(_) => "Key",
        })
    }
}

struct Handler {
    hop: Hop,
    known: KnownKeys,
    approved: HashSet<String>,
    learn: Option<PathBuf>,
    /// Dropped with the connection.
    _alive: oneshot::Sender<()>,
}

impl client::Handler for Handler {
    type Error = Problem;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Problem> {
        // Certificates are not asked for, so this is never one.
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else { return Ok(false) };
        self.check(key).map(|()| true).map_err(Problem::Key)
    }
}

impl Handler {
    fn check(&self, key: &PublicKey) -> Result<(), DbError> {
        let Hop { host, port, .. } = &self.hop;
        let failed = |text: String, kind| Err(DbError::new(Stage::SshReach, text).with_kind(kind));
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        match self.known.check(key) {
            Verdict::Known => Ok(()),
            Verdict::Changed => failed(
                format!(
                    "The key of the SSH server {host}:{port} is not the one that is known. Someone \
                     may be listening in, or the server was set up again. Ask its administrator. \
                     To connect, the old key must be removed from the known_hosts file by hand. \
                     The new key is {fingerprint}."
                ),
                ErrorKind::HostKeyChanged,
            ),
            Verdict::Unknown if self.approved.contains(&fingerprint) => {
                // If it cannot be written, the user is asked again next time.
                if let Some(file) = &self.learn {
                    let _ = known_hosts::learn(file, host, *port, key);
                }
                Ok(())
            }
            Verdict::Unknown => failed(
                format!("The SSH server {host}:{port} is not known yet."),
                ErrorKind::HostKeyUnknown { fingerprint },
            ),
        }
    }
}

/// Fails with the step's name if the work takes too long.
async fn within<T>(
    time: Duration,
    stage: Stage,
    work: impl Future<Output = Result<T, DbError>>,
) -> Result<T, DbError> {
    timeout(time, work).await.unwrap_or_else(|| {
        let text = match stage {
            Stage::DatabaseReach => "The database server did not answer the SSH server in time.",
            _ => "The SSH server did not answer in time.",
        };
        Err(DbError::new(stage, text).with_kind(ErrorKind::TimedOut))
    })
}

async fn dial(hop: &Hop) -> Result<TcpStream, DbError> {
    let connected = TcpStream::connect((hop.host.as_str(), hop.port)).await;
    let stream = connected.map_err(|error| {
        let Hop { host, port, .. } = hop;
        let text = match error.kind() {
            io::ErrorKind::ConnectionRefused => format!("No SSH server listens at {host}:{port}."),
            _ if error.to_string().contains("lookup") => format!("There is no host named {host}."),
            kind => format!("The SSH server {host}:{port} cannot be reached: {kind}."),
        };
        DbError::new(Stage::SshReach, text)
    })?;
    // Without it, every small packet may wait for the one before.
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

fn handshake(error: &russh::Error, hop: &Hop) -> DbError {
    let Hop { host, port, .. } = hop;
    let text = match error {
        russh::Error::NoCommonAlgo { .. } => {
            format!("{host}:{port} offers only outdated encryption, which is not supported.")
        }
        russh::Error::Version => format!("{host}:{port} does not answer like an SSH server."),
        _ => format!(
            "The SSH server {host}:{port} closed the connection before login. It may block this \
             Mac for a while after failed logins."
        ),
    };
    DbError::new(Stage::SshReach, text)
}

type Channel = ChannelStream<Msg>;

async fn channel(handle: &Handle, target: &HostPort) -> Result<Channel, russh::Error> {
    // The address is resolved on the SSH server's side.
    let channel = handle
        .channel_open_direct_tcpip(target.host.clone(), target.port.into(), "127.0.0.1", 0)
        .await?;
    Ok(channel.into_stream())
}

fn no_channel(error: russh::Error, target: &HostPort, stage: Stage) -> DbError {
    let HostPort { host, port } = target;
    DbError::new(
        stage,
        match error {
            russh::Error::ChannelOpenFailure(ChannelOpenFailure::AdministrativelyProhibited) => {
                "The SSH server does not allow tunnels.".into()
            }
            russh::Error::ChannelOpenFailure(_) => {
                format!("The SSH server cannot reach {host}:{port}.")
            }
            _ => "The SSH connection was lost.".into(),
        },
    )
}

fn read_jump(text: &str) -> Result<(HostPort, String), DbError> {
    let failed = |text: &str| Err(DbError::new(Stage::SshReach, text));
    if text.contains(',') {
        return failed("Only one SSH jump host is supported, and the SSH config has more.");
    }
    let text = text.strip_prefix("ssh://").unwrap_or(text);
    let (user, server) = text.rsplit_once('@').unwrap_or(("", text));
    let (host, port) = match server.rsplit_once(':') {
        // More than one colon without brackets is an IPv6 address.
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => (host, port.parse()),
        _ => (server, Ok(PORT)),
    };
    let Ok(port) = port else {
        return failed("The SSH config has a jump host with a port that is not a number.");
    };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_owned();
    Ok((HostPort { host, port }, user.to_owned()))
}

/// Carries every connection to the local port over a channel of its own, until
/// the tunnel is closed or the SSH connection ends.
async fn serve(
    listener: TcpListener,
    mut path: Vec<Hopped>,
    target: HostPort,
    first: Channel,
    mut closed: watch::Receiver<bool>,
) {
    let Some(Hopped { handle, mut ended }) = path.pop() else { return };
    let handle = Arc::new(handle);
    let mut first = Some(first);
    let mut connections = tokio::task::JoinSet::new();
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            Some(_) = connections.join_next() => continue,
            _ = closed.changed() => break,
            _ = &mut ended => break,
        };
        let Ok((mut stream, _)) = accepted else {
            // Such as too many open files. Do not spin.
            crate::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let _ = stream.set_nodelay(true);
        let (handle, target, first) = (handle.clone(), target.clone(), first.take());
        connections.spawn(async move {
            let channel = match first {
                Some(channel) => Ok(channel),
                None => channel(&handle, &target).await,
            };
            if let Ok(mut channel) = channel {
                let _ = copy_bidirectional(&mut stream, &mut channel).await;
            }
        });
    }
    // Everything ends here: the port, the connections, then the SSH servers.
    drop(listener);
    connections.shutdown().await;
    let _ = handle.disconnect(Disconnect::ByApplication, "", "").await;
    for hop in path {
        let _ = hop.handle.disconnect(Disconnect::ByApplication, "", "").await;
    }
}

fn lost(_: russh::Error) -> DbError {
    DbError::new(Stage::SshLogin, "The SSH server closed the connection during login.")
}

async fn with_password(
    handle: &mut Handle,
    hop: &Hop,
    password: &SecretString,
) -> Result<bool, DbError> {
    let result = handle.authenticate_password(&hop.user, password.expose_secret()).await;
    let asks = match result.map_err(lost)? {
        AuthResult::Success => return Ok(true),
        AuthResult::Failure { remaining_methods, .. } => {
            remaining_methods.contains(&MethodKind::KeyboardInteractive)
        }
    };
    if !asks {
        return Ok(false);
    }
    // Some servers ask for the password as a question instead.
    let mut reply =
        handle.authenticate_keyboard_interactive_start(&hop.user, None).await.map_err(lost)?;
    let mut password = Some(password);
    loop {
        let answers = match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => match &prompts[..] {
                [] => Vec::new(),
                // Only the first hidden question, and only once: the next one may
                // be for a one-time code.
                [prompt] if !prompt.echo && password.is_some() => {
                    password.take().map(|p| p.expose_secret().to_owned()).into_iter().collect()
                }
                _ => {
                    return Err(DbError::new(
                        Stage::SshLogin,
                        "The SSH server asks for more than a password. One-time codes are not \
                         supported.",
                    ));
                }
            },
        };
        reply = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(lost)?;
    }
}

async fn with_key(
    handle: &mut Handle,
    hop: &Hop,
    path: &Path,
    passphrase: Option<&SecretString>,
) -> Result<bool, DbError> {
    let (path, passphrase) = (path.to_owned(), passphrase.cloned());
    // Unlocking a key is slow on purpose.
    let loaded = tokio::task::spawn_blocking(move || read_key(&path, passphrase.as_ref())).await;
    let failed = |text| {
        let kind = if text == LOCKED { ErrorKind::PassphraseNeeded } else { ErrorKind::Other };
        DbError::new(Stage::SshLogin, text).with_kind(kind)
    };
    let key = loaded.unwrap_or(Err("The SSH key cannot be read.")).map_err(failed)?;
    let hash = hash_for(handle, key.public_key()).await?;
    let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
    let result = handle.authenticate_publickey(&hop.user, key).await.map_err(lost)?;
    Ok(result.success())
}

const LOCKED: &str = "The SSH key needs its passphrase.";

fn read_key(path: &Path, passphrase: Option<&SecretString>) -> Result<PrivateKey, &'static str> {
    use russh::keys::Error;
    let passphrase = passphrase.map(|p| p.expose_secret());
    load_secret_key(path, passphrase).map_err(|error| match error {
        Error::IO(e) if e.kind() == io::ErrorKind::NotFound => "The SSH key file does not exist.",
        Error::IO(_) => "The SSH key file cannot be read.",
        Error::KeyIsEncrypted => LOCKED,
        _ if passphrase.is_some() => "The SSH key cannot be unlocked with this passphrase.",
        _ => "The SSH key file has a format that is not supported.",
    })
}

/// RSA keys need a hash that the server also knows.
async fn hash_for(handle: &Handle, key: &PublicKey) -> Result<Option<HashAlg>, DbError> {
    if !matches!(key.algorithm(), Algorithm::Rsa { .. }) {
        return Ok(None);
    }
    // A server that does not say knows at least this one.
    let best = handle.best_supported_rsa_hash().await.map_err(lost)?;
    Ok(best.unwrap_or(Some(HashAlg::Sha256)))
}

async fn with_agent(
    handle: &mut Handle,
    hop: &Hop,
    socket: Option<&Path>,
) -> Result<bool, DbError> {
    let failed = |text: &str| DbError::new(Stage::SshLogin, text);
    let missing = || failed("No SSH agent is running. Choose a key file or a password instead.");
    let mut agent =
        AgentClient::connect_uds(socket.ok_or_else(missing)?).await.map_err(|_| missing())?;
    let identities = agent.request_identities().await;
    let mut identities = identities.map_err(|_| failed("The SSH agent does not answer."))?;
    if identities.is_empty() {
        return Err(failed("The SSH agent holds no keys. Add one with ssh-add."));
    }
    // Servers allow few attempts, so the key from the SSH config goes first.
    if let Some(public) = hop.identity_file.as_ref().map(|f| f.with_added_extension("pub"))
        && let Ok(wanted) = russh::keys::load_public_key(public)
    {
        identities.sort_by_key(|i| match i {
            AgentIdentity::PublicKey { key, .. } => key.key_data() != wanted.key_data(),
            AgentIdentity::Certificate { .. } => true,
        });
    }
    for identity in identities {
        let result = match identity {
            AgentIdentity::PublicKey { key, .. } => {
                let hash = hash_for(handle, &key).await?;
                handle.authenticate_publickey_with(&hop.user, key, hash, &mut agent).await
            }
            AgentIdentity::Certificate { certificate, .. } => {
                let user = &hop.user;
                handle.authenticate_certificate_with(user, certificate, None, &mut agent).await
            }
        };
        match result {
            Ok(result) if result.success() => return Ok(true),
            // The agent may refuse one key, for example when the user says no.
            _ if handle.is_closed() => {
                return Err(failed(
                    "The SSH server closed the connection. It may allow fewer attempts than the \
                     SSH agent has keys. Choose a key file instead.",
                ));
            }
            _ => {}
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jump_hosts_as_ssh_writes_them() {
        for (text, host, port, user) in [
            ("jump", "jump", 22, ""),
            ("me@jump:2222", "jump", 2222, "me"),
            ("ssh://me@jump", "jump", 22, "me"),
            ("[::1]:2222", "::1", 2222, ""),
            ("::1", "::1", 22, ""),
        ] {
            let (server, found) = read_jump(text).unwrap();
            assert_eq!((&*server.host, server.port, &*found), (host, port, user), "{text}");
        }
        assert!(read_jump("a,b").is_err());
        assert!(read_jump("a:b").is_err());
    }
}
