//! Sessions, TLS and what the server says about itself (M2-4).

use std::time::Duration;

use raptor_db::{
    ConnectSpec, DbError, Engine, ErrorKind, HostPort, Limits, ResultPart, ResultSink, Route,
    RowBatch, RunId, RunSummary, Session, Stage, Statement, TlsMode, TlsSettings, ValueKind,
    block_on, mysql::MySqlEngine,
};

use crate::lab;

pub const VERSIONS: [&str; 3] = ["MYSQL80", "MYSQL84", "MYSQL97"];

/// A login as `app`, verified with the lab's own authority.
pub fn spec() -> ConnectSpec {
    login(lab::APP)
}

pub fn login((user, password): (&str, &str)) -> ConnectSpec {
    ConnectSpec {
        user: user.into(),
        password: Some(password.into()),
        database: None,
        default_schema: None,
        tls: TlsSettings { mode: TlsMode::Verify, ca_file: Some(lab::authority()) },
        read_only: false,
        time_zone: None,
        timeout: Duration::from_secs(10),
    }
}

pub fn route(server: &str) -> Route {
    Route::direct(&HostPort { host: "127.0.0.1".into(), port: lab::port(server) })
}

pub fn connect(server: &str, spec: &ConnectSpec) -> Result<Box<dyn Session>, DbError> {
    block_on(MySqlEngine::default().connect(spec, route(server)))
}

/// Runs a statement and collects what arrives.
pub fn run(
    session: &mut dyn Session,
    text: &str,
) -> Result<(Vec<ResultPart>, RunSummary), DbError> {
    let (sender, receiver): (ResultSink, _) = async_channel::unbounded();
    let statement = Statement {
        run: RunId(1),
        text: text.into(),
        row_limit: Default::default(),
        counted: false,
    };
    let summary =
        block_on(session.run(statement, Limits { rows: None, ..Limits::default() }, sender))?;
    let mut parts = Vec::new();
    while let Ok(part) = receiver.try_recv() {
        parts.push(part);
    }
    Ok((parts, summary))
}

/// The first value of the first row.
pub fn value(session: &mut dyn Session, text: &str) -> String {
    let (parts, _) = run(session, text).unwrap();
    let rows = parts.iter().find_map(|p| match p {
        ResultPart::Rows(rows) => Some(rows),
        _ => None,
    });
    String::from_utf8_lossy(rows.and_then(|r| r.value(0, 0)).unwrap_or(b"NULL")).into_owned()
}

fn refused(server: &str, spec: &ConnectSpec) -> DbError {
    match connect(server, spec) {
        Ok(_) => panic!("{server} must be refused"),
        Err(error) => error,
    }
}

#[test]
fn a_verified_session_on_every_version() {
    for (server, version) in VERSIONS.into_iter().zip([(8, 0), (8, 4), (9, 7)]) {
        let mut session = connect(server, &spec()).unwrap();
        let info = session.server().clone();
        assert!(info.encrypted, "{server}");
        assert_eq!((info.settings.version.major, info.settings.version.minor), version);
        assert!(info.settings.has_mode("ONLY_FULL_GROUP_BY"), "{:?}", info.settings);
        assert!(!info.settings.name_case.ignores_case());
        let id = value(&mut *session, "SELECT CONNECTION_ID()");
        assert_eq!(id, info.connection_id.to_string());
        assert_eq!(value(&mut *session, "SELECT @@collation_connection"), "utf8mb4_0900_ai_ci");
        block_on(session.ping()).unwrap();
        block_on(session.close());
    }
    let session = connect("LOWERCASE", &spec()).unwrap();
    assert!(session.server().settings.name_case.ignores_case());
}

#[test]
fn a_server_that_cannot_be_verified_is_refused() {
    let error = refused("NOTLS", &spec());
    assert_eq!((error.stage, &error.kind), (Stage::DatabaseReach, &ErrorKind::TlsRefused));
    assert!(error.message.contains("does not offer"), "{error}");

    let error = refused("WRONGHOST", &spec());
    assert_eq!((error.stage, &error.kind), (Stage::DatabaseReach, &ErrorKind::TlsRefused));
    assert!(error.message.contains("another host name"), "{error}");

    // Without the lab's authority, only the public ones are trusted.
    let mut unknown = spec();
    unknown.tls.ca_file = None;
    let error = refused("MYSQL84", &unknown);
    assert_eq!(error.kind, ErrorKind::TlsRefused);
    assert!(error.message.contains("authority"), "{error}");
}

#[test]
fn the_real_host_is_verified_not_the_dialed_one() {
    let target = |host: &str| HostPort { host: host.into(), port: 3306 };
    let through =
        |host: &str| Route::tunnel(lab::port("MYSQL84"), &target(host), std::sync::Arc::new(()));
    let engine = MySqlEngine::default();
    // The certificate names `mysql84` and also 127.0.0.1, which must not help.
    assert!(block_on(engine.connect(&spec(), through("mysql84"))).is_ok());
    let error = block_on(engine.connect(&spec(), through("db.example.com"))).err().unwrap();
    assert!(error.message.contains("another host name"), "{error}");
}

#[test]
fn without_verification_it_is_still_encrypted() {
    let mut unverified = spec();
    unverified.tls = TlsSettings { mode: TlsMode::RequireUnverified, ca_file: None };
    for server in ["MYSQL84", "WRONGHOST"] {
        assert!(connect(server, &unverified).unwrap().server().encrypted, "{server}");
    }
    assert_eq!(refused("NOTLS", &unverified).kind, ErrorKind::TlsRefused);
}

#[test]
fn tls_can_be_turned_off() {
    let mut plain = spec();
    plain.tls = TlsSettings { mode: TlsMode::Off, ca_file: None };
    for server in ["NOTLS", "MYSQL84"] {
        assert!(!connect(server, &plain).unwrap().server().encrypted, "{server}");
    }
}

#[test]
fn failures_name_the_step_and_keep_the_servers_words() {
    let error = refused("MYSQL84", &login(("app", "wrong")));
    assert_eq!((error.stage, error.code.as_deref()), (Stage::DatabaseLogin, Some("1045")));
    assert!(error.message.starts_with("Access denied"), "{error}");

    let mut no_schema = spec();
    no_schema.default_schema = Some("shop_missing".into());
    let error = refused("MYSQL84", &no_schema);
    assert_eq!(error.stage, Stage::DatabaseLogin);
    assert!(error.code.is_some());

    let nowhere = Route::direct(&HostPort { host: "127.0.0.1".into(), port: 1 });
    let error = block_on(MySqlEngine::default().connect(&spec(), nowhere)).err().unwrap();
    assert_eq!(error.stage, Stage::DatabaseReach);
    assert!(error.message.contains("Nothing listens"), "{error}");

    let nobody = Route::direct(&HostPort { host: "no-such-host.invalid".into(), port: 1 });
    let error = block_on(MySqlEngine::default().connect(&spec(), nobody)).err().unwrap();
    assert!(error.message.contains("no host with this name"), "{error}");

    // It accepts the connection and never says a word.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let mut hurried = spec();
    hurried.timeout = Duration::from_millis(300);
    let silent_route = Route::direct(&HostPort { host: "127.0.0.1".into(), port });
    let error = block_on(MySqlEngine::default().connect(&hurried, silent_route)).err().unwrap();
    assert_eq!((error.stage, error.kind), (Stage::DatabaseReach, ErrorKind::TimedOut));
}

#[test]
fn a_statements_error_leaves_the_session_usable() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let error = run(&mut *session, "SELECT * FROM shop.nothing").unwrap_err();
    assert_eq!((error.stage, error.code.as_deref()), (Stage::Statement, Some("1146")));
    assert_eq!(error.kind, ErrorKind::Other);
    assert_eq!(value(&mut *session, "SELECT 1"), "1");
}

#[test]
fn a_lost_connection_is_reported_and_stays_lost() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let id = session.server().connection_id;
    lab::run(&["mysql", "mysql84", &format!("KILL {id}")]);
    for _ in 0..2 {
        let error = run(&mut *session, "SELECT 1").unwrap_err();
        assert_eq!(error.kind, ErrorKind::ConnectionLost);
    }
    assert_eq!(block_on(session.ping()).unwrap_err().kind, ErrorKind::ConnectionLost);
}

#[test]
fn settings_are_applied_at_login() {
    let mut careful = spec();
    careful.read_only = true;
    careful.time_zone = Some("+05:30".into());
    careful.default_schema = Some("shop".into());
    let mut session = connect("MYSQL84", &careful).unwrap();
    assert_eq!(value(&mut *session, "SELECT @@time_zone"), "+05:30");
    assert_eq!(value(&mut *session, "SELECT DATABASE()"), "shop");
    let error = run(&mut *session, "DELETE FROM products WHERE id = -1").unwrap_err();
    assert_eq!(error.code.as_deref(), Some("1792"), "{error}");

    let mut bad = spec();
    bad.time_zone = Some("'; DROP".into());
    assert!(refused("MYSQL84", &bad).message.contains("time zone"));
}

#[test]
fn a_server_cannot_read_a_file_from_this_mac() {
    lab::run(&[
        "mysql",
        "mysql80",
        "SET GLOBAL local_infile = 1; CREATE DATABASE IF NOT EXISTS lab_infile; CREATE TABLE IF NOT EXISTS lab_infile.t (line TEXT)",
    ]);
    let mut session = connect("MYSQL80", &login(lab::ROOT)).unwrap();
    let error = run(&mut *session, "LOAD DATA LOCAL INFILE '/etc/hosts' INTO TABLE lab_infile.t")
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ConnectionLost);
    assert!(error.message.contains("LOCAL INFILE"), "{error}");
    let mut other = connect("MYSQL80", &login(lab::ROOT)).unwrap();
    assert_eq!(value(&mut *other, "SELECT COUNT(*) FROM lab_infile.t"), "0");
}

#[test]
fn values_arrive_as_the_server_wrote_them() {
    for server in VERSIONS {
        let mut utc = spec();
        utc.time_zone = Some("+00:00".into());
        let mut session = connect(server, &utc).unwrap();
        let (parts, _) = run(&mut *session, "SELECT * FROM lab.wide ORDER BY id").unwrap();
        let [ResultPart::Columns(columns), ResultPart::Rows(rows), ResultPart::End(_)] = &parts[..]
        else {
            panic!("{parts:?}");
        };
        let at = |name: &str| columns.iter().position(|c| c.name == name).unwrap();
        let get = |rows: &RowBatch, name: &str| rows.value(0, at(name)).map(<[u8]>::to_vec);
        for (name, kind, expected) in [
            ("big", ValueKind::Integer, "-9223372036854775808"),
            ("ubig", ValueKind::Integer, "18446744073709551615"),
            (
                "dec_value",
                ValueKind::Decimal,
                "12345678901234567890123456789012345.123456789012345678901234567890",
            ),
            ("d", ValueKind::Float, "0.1"),
            ("t", ValueKind::Text, "Zeile 1\nZeile 2, \"quoted\"\t😀"),
            ("empty_text", ValueKind::Text, ""),
            ("day", ValueKind::Temporal, "2026-02-28"),
            ("at", ValueKind::Temporal, "2026-02-28 23:59:59.123456"),
            ("tm", ValueKind::Temporal, "-838:59:59.000000"),
            ("e", ValueKind::Text, "y"),
            ("s", ValueKind::Text, "a,b"),
        ] {
            assert_eq!(columns[at(name)].kind, kind, "{server} {name}");
            assert_eq!(get(rows, name).unwrap(), expected.as_bytes(), "{server} {name}");
        }
        assert_eq!(get(rows, "raw").unwrap(), [0, 0xff, 0x10]);
        assert_eq!(columns[at("raw")].kind, ValueKind::Binary);
        assert_eq!(columns[at("ubig")].type_name, "bigint unsigned");
        assert_eq!(columns[at("e")].type_name, "enum");
        assert_eq!(columns[at("big")].table.as_deref(), Some("wide"));
        assert_eq!(get(rows, "nothing"), None);
        assert!((1..columns.len()).all(|c| rows.value(1, c).is_none()));
    }
}

#[test]
fn many_rows_and_several_results_arrive_in_order() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let (parts, summary) = run(&mut *session, "SELECT n FROM lab.numbers ORDER BY n").unwrap();
    let rows: usize =
        parts.iter().map(|p| if let ResultPart::Rows(r) = p { r.len() } else { 0 }).sum();
    assert_eq!(rows, 100_000);
    assert!(!summary.in_transaction);

    let (_, summary) =
        run(&mut *session, "CREATE TEMPORARY TABLE lab.t1 SELECT 1 AS a UNION SELECT 2").unwrap();
    assert_eq!(summary.affected_rows, 2);
    assert!(run(&mut *session, "START TRANSACTION").unwrap().1.in_transaction);
    assert!(run(&mut *session, "SELECT 1").unwrap().1.in_transaction);
    assert!(!run(&mut *session, "ROLLBACK").unwrap().1.in_transaction);
}
