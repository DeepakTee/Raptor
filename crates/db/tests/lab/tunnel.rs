//! SSH tunnels (M2-5). Every test has its own folder in place of `~/.ssh`.

use std::{
    fs,
    net::{TcpStream, UdpSocket},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use raptor_db::{
    DbError, Engine, ErrorKind, HostPort, Route, Session, Stage, Transport, block_on,
    mysql::MySqlEngine,
    ssh::{SshFiles, SshLogin, SshSettings, SshTunnel},
};
use tempfile::TempDir;

use crate::{
    lab,
    sessions::{spec, value},
};

/// Tests that change the shared SSH server take this, and so do those it would break.
static SERVER: Mutex<()> = Mutex::new(());

fn server() -> std::sync::MutexGuard<'static, ()> {
    SERVER.lock().unwrap_or_else(|e| e.into_inner())
}

struct Home {
    folder: TempDir,
    files: SshFiles,
}

fn home() -> Home {
    let folder = tempfile::tempdir().unwrap();
    let ssh = folder.path().join(".ssh");
    let files = SshFiles {
        known_hosts: vec![ssh.join("known_hosts")],
        config: ssh.join("config"),
        agent: None,
        home: folder.path().into(),
    };
    Home { folder, files }
}

impl Home {
    fn known_hosts(&self) -> PathBuf {
        self.files.known_hosts[0].clone()
    }
}

fn target(host: &str) -> HostPort {
    HostPort { host: host.into(), port: 3306 }
}

fn settings(login: SshLogin) -> SshSettings {
    SshSettings {
        server: HostPort { host: "127.0.0.1".into(), port: lab::port("SSH") },
        user: lab::SSH_USER.into(),
        login,
        jump: None,
        timeout: Duration::from_secs(10),
    }
}

fn key(name: &str, passphrase: Option<&str>) -> SshLogin {
    SshLogin::KeyFile { path: lab::ssh_file(name), passphrase: passphrase.map(Into::into) }
}

/// Opens a route, approving each unknown key as a user would.
fn open(tunnel: &SshTunnel, to: &HostPort) -> Result<Route, DbError> {
    loop {
        match block_on(tunnel.open(to)) {
            Err(DbError { kind: ErrorKind::HostKeyUnknown { fingerprint }, .. }) => {
                tunnel.approve(&fingerprint);
            }
            other => return other,
        }
    }
}

fn failure(result: Result<Route, DbError>) -> DbError {
    result.expect_err("this must fail")
}

fn session(route: Route) -> Box<dyn Session> {
    block_on(MySqlEngine::default().connect(&spec(), route)).unwrap()
}

fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(5), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn listens(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_ok()
}

#[test]
fn every_way_to_log_in_reaches_a_hidden_database_with_tls() {
    let _server = server();
    for login in [
        key("client_plain", None),
        key("client_rsa", None),
        key("client_locked", Some(lab::KEY_PASSPHRASE)),
        SshLogin::Password(lab::SSH_PASSWORD.into()),
    ] {
        let home = home();
        let tunnel = SshTunnel::new(settings(login), home.files.clone());
        let mut session = session(open(&tunnel, &target("hidden")).unwrap());
        assert!(session.server().encrypted);
        assert_eq!(value(&mut *session, "SELECT COUNT(*) FROM shop.orders"), "3");
    }
}

#[test]
fn a_cancel_goes_through_the_same_tunnel() {
    let _server = server();
    let home = home();
    let tunnel = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    let mut session = session(open(&tunnel, &target("hidden")).unwrap());
    let canceller = session.canceller();
    let cancel = raptor_db::spawn(async move {
        raptor_db::sleep(Duration::from_millis(200)).await;
        canceller.cancel(raptor_db::RunId(1)).await
    });
    let start = std::time::Instant::now();
    let result = crate::sessions::run(&mut *session, "SELECT SLEEP(60), 1 FROM lab.numbers");
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(3));
    block_on(cancel).unwrap().unwrap();
    assert_eq!(value(&mut *session, "SELECT 1"), "1");
}

#[test]
fn tls_checks_the_real_host_behind_the_tunnel() {
    let _server = server();
    let home = home();
    let tunnel = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    for (host, expected) in [("wronghost", "another host name"), ("notls", "does not offer")] {
        let route = open(&tunnel, &target(host)).unwrap();
        let error = block_on(MySqlEngine::default().connect(&spec(), route)).err().unwrap();
        assert_eq!((error.stage, &error.kind), (Stage::DatabaseReach, &ErrorKind::TlsRefused));
        assert!(error.message.contains(expected), "{error}");
    }
}

struct Agent(Child);

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn keys_from_an_agent() {
    let _server = server();
    let mut home = home();
    let socket = home.folder.path().join("agent");
    let mut agent = Command::new("ssh-agent");
    let agent = agent.arg("-D").arg("-a").arg(&socket).stdout(Stdio::null()).spawn();
    let _agent = Agent(agent.unwrap());
    wait_until("the agent starts", || socket.exists());
    home.files.agent = Some(socket.clone());
    let login = || settings(SshLogin::Agent { passphrase: None });
    let tunnel = SshTunnel::new(login(), home.files.clone());
    let error = failure(open(&tunnel, &target("hidden")));
    assert_eq!(error.stage, Stage::SshLogin);
    assert!(error.message.contains("holds no keys"), "{error}");

    for key in ["client_rsa", "client_plain"] {
        let mut add = Command::new("ssh-add");
        let add = add.arg("-q").arg(lab::ssh_file(key)).env("SSH_AUTH_SOCK", &socket);
        assert!(add.status().unwrap().success());
        session(open(&tunnel, &target("hidden")).unwrap());
    }

    home.files.agent = None;
    let error = failure(open(&SshTunnel::new(login(), home.files.clone()), &target("hidden")));
    assert!(error.message.contains("No SSH agent"), "{error}");
}

#[test]
fn failed_logins_say_why() {
    let _server = server();
    for (login, expected) in [
        (key("client_locked", None), "needs its passphrase"),
        (key("client_locked", Some("wrong")), "cannot be unlocked"),
        (key("missing", None), "does not exist"),
        (key("host_key", None), "did not accept the user name and key"),
        (key("client_plain.pub", None), "not supported"),
        (SshLogin::Password("wrong".into()), "did not accept the user name and password"),
    ] {
        let home = home();
        let error =
            failure(open(&SshTunnel::new(settings(login), home.files.clone()), &target("hidden")));
        assert_eq!(error.stage, Stage::SshLogin, "{error}");
        assert!(error.message.contains(expected), "{expected}: {error}");
    }
}

#[test]
fn failures_name_the_step() {
    let _server = server();
    let home = home();
    let mut nowhere = settings(key("client_plain", None));
    nowhere.server.port = 1;
    let error = failure(open(&SshTunnel::new(nowhere, home.files.clone()), &target("hidden")));
    assert_eq!(error.stage, Stage::SshReach);
    assert!(error.message.contains("No SSH server listens"), "{error}");

    let mut not_ssh = settings(key("client_plain", None));
    not_ssh.server.port = lab::port("MYSQL84");
    not_ssh.timeout = Duration::from_secs(1);
    let error = failure(open(&SshTunnel::new(not_ssh, home.files.clone()), &target("hidden")));
    assert_eq!(error.stage, Stage::SshReach, "{error}");

    let tunnel = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    for unreachable in [target("no-such-host"), HostPort { host: "hidden".into(), port: 1 }] {
        let error = failure(open(&tunnel, &unreachable));
        assert_eq!(error.stage, Stage::DatabaseReach);
        assert!(error.message.contains("cannot reach"), "{error}");
    }
}

#[test]
fn an_unknown_key_needs_approval_and_is_remembered() {
    let _server = server();
    let home = home();
    // A wrong password shows that the key is checked before any login (CON-5).
    let wrong = SshLogin::Password("wrong".into());
    let tunnel = SshTunnel::new(settings(wrong), home.files.clone());
    for _ in 0..2 {
        let error = failure(block_on(tunnel.open(&target("hidden"))));
        assert_eq!(error.stage, Stage::SshReach);
        assert!(matches!(&error.kind, ErrorKind::HostKeyUnknown { fingerprint }
            if fingerprint.starts_with("SHA256:")));
        assert!(!home.known_hosts().exists());
    }
    tunnel.approve("SHA256:of-another-key");
    assert!(block_on(tunnel.open(&target("hidden"))).is_err());
    assert!(!home.known_hosts().exists());
    assert_eq!(failure(open(&tunnel, &target("hidden"))).stage, Stage::SshLogin);

    let text = fs::read_to_string(home.known_hosts()).unwrap();
    assert!(text.starts_with(&format!("[127.0.0.1]:{} ssh-ed25519 ", lab::port("SSH"))));
    // `ssh` itself agrees with what was written.
    let host = format!("[127.0.0.1]:{}", lab::port("SSH"));
    let mut find = Command::new("ssh-keygen");
    let found = find.args(["-F", &host, "-f"]).arg(home.known_hosts()).output().unwrap();
    assert!(found.status.success());

    // Another tunnel, as after a restart, does not ask again.
    let again = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    assert!(block_on(again.open(&target("hidden"))).is_ok());
}

#[test]
fn a_changed_key_is_refused_for_good() {
    let _server = server();
    let home = home();
    let tunnel = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    drop(open(&tunnel, &target("hidden")).unwrap());
    let before = fs::read(home.known_hosts()).unwrap();

    lab::run(&["rotate-host-key"]);
    let attempt = || {
        let new = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
        let error = failure(block_on(new.open(&target("hidden"))));
        // Approving it changes nothing.
        let shown = error.message.rsplit("SHA256:").next().unwrap().trim_end_matches('.');
        new.approve(&format!("SHA256:{shown}"));
        (error, failure(block_on(new.open(&target("hidden")))))
    };
    let (first, second) = attempt();
    lab::run(&["restore-host-key"]);
    for error in [first, second] {
        assert_eq!((error.stage, error.kind), (Stage::SshReach, ErrorKind::HostKeyChanged));
    }
    assert_eq!(fs::read(home.known_hosts()).unwrap(), before);
    let restored = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    wait_until("the first key is back", || block_on(restored.open(&target("hidden"))).is_ok());
}

#[test]
fn through_a_jump_host() {
    let _server = server();
    let home = home();
    let inner = HostPort { host: "inner".into(), port: 22 };
    let jump = HostPort { host: "127.0.0.1".into(), port: lab::port("JUMP") };
    let mut by_hand = settings(key("client_plain", None));
    by_hand.server = inner.clone();
    by_hand.jump = Some((jump.clone(), lab::SSH_USER.into()));
    let tunnel = SshTunnel::new(by_hand, home.files.clone());
    // Both servers' keys are checked, the jump host's first.
    for expected in [format!("127.0.0.1:{}", jump.port), "inner:22".into()] {
        let error = failure(block_on(tunnel.open(&target("hidden"))));
        assert!(error.message.contains(&expected), "{error}");
        let ErrorKind::HostKeyUnknown { fingerprint } = error.kind else { panic!("{error}") };
        tunnel.approve(&fingerprint);
        if expected != "inner:22" {
            // Both use one key here, so the first approval covers the second.
            break;
        }
    }
    session(open(&tunnel, &target("hidden")).unwrap());
    let known = fs::read_to_string(home.known_hosts()).unwrap();
    assert!(known.contains("inner ssh-ed25519"), "{known}");
}

#[test]
fn settings_from_the_ssh_config() {
    let _server = server();
    let home = home();
    fs::create_dir(home.files.config.parent().unwrap()).unwrap();
    let config = format!(
        "Host shop\n  HostName inner\n  ProxyJump way-in\n  User {user}\n  IdentityFile {key}\n\
         Host way-in\n  HostName 127.0.0.1\n  Port {port}\n  User {user}\n",
        user = lab::SSH_USER,
        key = lab::ssh_file("client_plain").display(),
        port = lab::port("JUMP"),
    );
    fs::write(&home.files.config, config).unwrap();
    let from_config = SshSettings {
        server: HostPort { host: "shop".into(), port: 22 },
        user: String::new(),
        ..settings(key("client_plain", None))
    };
    session(open(&SshTunnel::new(from_config, home.files.clone()), &target("hidden")).unwrap());
}

#[test]
fn sessions_share_one_tunnel_that_closes_with_the_last() {
    let _server = server();
    let home = home();
    let tunnel = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    let first = open(&tunnel, &target("hidden")).unwrap();
    let port = first.dial.port;
    let mut one = session(first);
    let mut two = session(open(&tunnel, &target("hidden")).unwrap());
    let third = open(&tunnel, &target("hidden")).unwrap();
    assert_eq!(third.dial, HostPort { host: "127.0.0.1".into(), port });
    drop(third);
    assert_eq!(value(&mut *one, "SELECT 1"), "1");
    block_on(one.close());
    assert_eq!(value(&mut *two, "SELECT 2"), "2");
    assert!(listens(port));
    drop(two);
    wait_until("the port closes", || !listens(port));
    // The next session gets a new tunnel.
    session(open(&tunnel, &target("hidden")).unwrap());
}

#[test]
fn the_port_is_closed_to_other_machines() {
    let _server = server();
    let home = home();
    let tunnel = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    let route = open(&tunnel, &target("hidden")).unwrap();
    // This Mac's address on the network. Nothing is sent to find it out.
    let probe = UdpSocket::bind("0.0.0.0:0").unwrap();
    probe.connect("192.0.2.1:9").expect("this test needs a network connection");
    let address = probe.local_addr().unwrap().ip();
    assert!(!address.is_loopback());
    let time = Duration::from_millis(500);
    let from_outside = TcpStream::connect_timeout(&(address, route.dial.port).into(), time);
    assert!(from_outside.is_err());
    assert!(listens(route.dial.port));
}

#[test]
fn closing_ends_every_session_at_once() {
    let _server = server();
    let home = home();
    let tunnel = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    let mut session = session(open(&tunnel, &target("hidden")).unwrap());
    let port = open(&tunnel, &target("hidden")).unwrap().dial.port;
    tunnel.close();
    wait_until("the port closes", || !listens(port));
    assert_eq!(block_on(session.ping()).unwrap_err().kind, ErrorKind::ConnectionLost);
    self::session(open(&tunnel, &target("hidden")).unwrap());
}

#[test]
fn a_lost_ssh_connection_closes_the_port() {
    let _server = server();
    let home = home();
    let tunnel = SshTunnel::new(settings(key("client_plain", None)), home.files.clone());
    let route = open(&tunnel, &target("hidden")).unwrap();
    let port = route.dial.port;
    let mut session = session(route);
    lab::run(&["drop-ssh", "ssh"]);
    wait_until("the port closes", || !listens(port));
    assert_eq!(block_on(session.ping()).unwrap_err().kind, ErrorKind::ConnectionLost);
    // The dead session still holds its route, and must not keep the dead tunnel.
    self::session(open(&tunnel, &target("hidden")).unwrap());
}
