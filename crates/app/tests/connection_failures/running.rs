//! Running statements on real servers through the service (M4-3).

use super::*;

pub(super) fn command(profile: &Profile, tab: u64, text: &str) -> Command {
    Command::Run {
        tab: TabId(tab),
        profile: id(profile),
        current_schema: None,
        text: text.into(),
        part: RunPart::All,
        values: Vec::new(),
        approved: Vec::new(),
    }
}

impl App {
    fn query(&self, profile: &Profile, tab: u64, text: &str) -> Vec<EventKind> {
        self.run(command(profile, tab, text))
    }

    /// The first value of the last result.
    pub(super) fn value(&self, profile: &Profile, tab: u64, text: &str) -> String {
        let events = self.query(profile, tab, text);
        assert!(finished(&events), "{text}: {:?}", events.last());
        let result = events.iter().rev().find_map(|event| match event {
            EventKind::ResultStarted { result, .. } => Some(*result),
            _ => None,
        });
        match self.service.result(result.unwrap()).unwrap().value(0, 0) {
            Some(CellValue::Text(text)) => text,
            other => panic!("{text}: {other:?}"),
        }
    }
}

fn error(events: &[EventKind]) -> &ServiceError {
    match events.last() {
        Some(EventKind::Failed(error)) => error,
        other => panic!("it should fail, not {other:?}"),
    }
}

fn state(events: &[EventKind]) -> TabSession {
    let state = |event: &EventKind| match event {
        EventKind::SessionChanged { state, .. } => Some(state.clone()),
        _ => None,
    };
    events.iter().rev().find_map(state).expect("the session has changed")
}

/// As root, in a schema of its own.
fn root(server: &str, schema: &str) -> (App, Profile) {
    let mut app = app();
    app.passwords = vec![(SecretKind::DatabasePassword, lab::ROOT.1.into())];
    let mut profile = direct("localhost", lab::port(server));
    profile.user = lab::ROOT.0.into();
    app.save(&profile);
    let text = format!("DROP DATABASE IF EXISTS {schema}; CREATE DATABASE {schema}; USE {schema}");
    let events = app.query(&profile, 1, &text);
    assert!(finished(&events), "{events:?}");
    assert_eq!(state(&events).current_schema.as_deref(), Some(schema));
    (app, profile)
}

#[test]
fn two_tabs_keep_separate_transactions() {
    for server in VERSIONS {
        let (app, profile) = root(server, "lab_tabs");
        app.query(&profile, 1, "CREATE TABLE t (a INT); INSERT INTO t VALUES (1)");
        let began = app.query(&profile, 1, "START TRANSACTION; UPDATE t SET a = 2 WHERE a = 1");
        assert!(state(&began).in_transaction);
        app.query(&profile, 2, "USE lab_tabs");
        assert_eq!(app.value(&profile, 2, "SELECT a FROM t"), "1");
        app.query(&profile, 2, "CREATE TEMPORARY TABLE mine (a INT)");
        assert!(matches!(
            error(&app.query(&profile, 1, "SELECT * FROM mine")),
            ServiceError::Database(_)
        ));
        let ended = app.query(&profile, 1, "COMMIT");
        assert!(!state(&ended).in_transaction);
        assert_eq!(app.value(&profile, 2, "SELECT a FROM t"), "2");
        // Without autocommit, a read opens one.
        let quiet = app.query(&profile, 2, "SET autocommit = 0; SELECT a FROM t");
        assert!(state(&quiet).in_transaction, "{server}");
        // Closing the tab rolls back.
        app.query(&profile, 2, "UPDATE t SET a = 3 WHERE a = 2");
        app.run(Command::CloseSession { tab: TabId(2) });
        assert_eq!(app.value(&profile, 1, "SELECT a FROM t"), "2");
        app.query(&profile, 1, "DROP DATABASE lab_tabs");
    }
}

#[test]
fn an_error_in_a_filled_statement_points_into_the_tab() {
    for server in VERSIONS {
        let (app, profile) = root(server, "lab_values");
        let sql = "SELECT 1; SELECT :a_long_name, , 2";
        let mut command = command(&profile, 1, sql);
        if let Command::Run { values, .. } = &mut command {
            values.push((":a_long_name".into(), Literal::Text("x".into())));
        }
        let position = failure(&app.run(command)).position;
        assert_eq!(position, sql.find(", 2"), "{server}");
        app.query(&profile, 1, "DROP DATABASE lab_values");
    }
}

#[test]
fn a_killed_session_is_replaced_and_says_what_was_lost() {
    let (app, profile) = root("MYSQL84", "lab_lost");
    app.query(&profile, 1, "CREATE TABLE t (a INT)");
    let end = |tab: u64| {
        let id = app.value(&profile, tab, "SELECT CONNECTION_ID()");
        lab::run(&["mysql", "mysql84", &format!("KILL {id}")]);
    };
    // The tab is used at once, so the statement itself finds out. It is not
    // sent again.
    let insert = "INSERT INTO lab_lost.t VALUES (1)";
    app.query(&profile, 1, "START TRANSACTION");
    app.query(&profile, 1, insert);
    end(1);
    let events = app.query(&profile, 1, insert);
    assert_eq!(failure(&events).kind, ErrorKind::ConnectionLost);
    assert!(!state(&events).open);
    let events = app.query(&profile, 1, "COMMIT");
    assert_eq!(error(&events), &ServiceError::SessionLost { transaction: true });
    assert!(state(&events).open);
    assert_eq!(app.value(&profile, 1, "SELECT COUNT(*) FROM lab_lost.t"), "0");
    // After a rest, the loss is found before anything is sent.
    app.query(&profile, 2, "SELECT 1");
    end(2);
    std::thread::sleep(Duration::from_secs(6));
    let events = app.query(&profile, 2, insert);
    assert!(finished(&events), "{events:?}");
    assert!(events.contains(&EventKind::Reconnected { tab: TabId(2) }));
    assert_eq!(app.value(&profile, 1, "SELECT COUNT(*) FROM lab_lost.t"), "1");
    app.query(&profile, 1, "DROP DATABASE lab_lost");
}

#[test]
fn ddl_reaches_the_schema_tree_and_completion() {
    let (app, profile) = root("MYSQL84", "lab_ddl");
    assert!(finished(&app.connect(&profile)));
    let wait = |what: &str, there: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !there() {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("{what}: {:?}", start.elapsed());
    };
    let columns = || {
        let catalog = app.service.catalog(&id(&profile)).unwrap();
        let table = catalog.schema("lab_ddl").and_then(|s| s.relation("t"));
        table.map(|t| t.def().columns.len()).unwrap_or_default()
    };
    app.query(&profile, 1, "CREATE TABLE t (a INT)");
    wait("CREATE TABLE", &|| columns() == 1);
    app.query(&profile, 1, "ALTER TABLE t ADD b INT");
    wait("ALTER TABLE", &|| columns() == 2);
    app.query(&profile, 1, "DROP TABLE t");
    wait("DROP TABLE", &|| columns() == 0);
    let dropped = app.query(&profile, 1, "DROP DATABASE lab_ddl");
    assert_eq!(state(&dropped).current_schema, None);
}

#[test]
fn a_read_only_profile_changes_nothing_on_a_real_server() {
    for server in VERSIONS {
        let (app, writer) = root(server, "lab_read_only");
        let setup = "CREATE TABLE t (a INT); INSERT INTO t VALUES (1); \
                     CREATE FUNCTION wipe() RETURNS INT DETERMINISTIC MODIFIES SQL DATA \
                     BEGIN DELETE FROM lab_read_only.t WHERE a > 0; RETURN 1; END";
        // One statement at a time, because the function holds semicolons.
        for text in setup.splitn(3, "; ") {
            let events = app.query(&writer, 1, &format!("DELIMITER $$\n{text}$$"));
            assert!(finished(&events), "{server} {text}: {:?}", events.last());
        }
        let mut reader = writer.clone();
        reader.id = "reader".into();
        reader.read_only = true;
        reader.default_schema = Some("lab_read_only".into());
        app.save(&reader);
        for text in [
            "DELETE FROM t WHERE a = 1",
            "SELECT 1; DELETE FROM t WHERE a = 1",
            "/*!80000 DELETE FROM t WHERE a = 1 */",
            "SELECT 1 /*! ; DELETE FROM t WHERE a = 1 */",
            "WITH x AS (SELECT 1) DELETE FROM t WHERE a = 1",
            "EXPLAIN ANALYZE DELETE FROM t WHERE a = 1",
            "SELECT wipe()",
            "SELECT `wipe`()",
            "DO wipe()",
            "SET @a = wipe()",
            "SHOW TABLES WHERE wipe()",
            "SELECT * FROM t INTO OUTFILE '/var/lib/mysql-files/raptor_read_only'",
            "PREPARE s FROM 'DELETE FROM t WHERE a = 1'; EXECUTE s",
            "SET SESSION TRANSACTION READ WRITE",
            "SET SESSION transaction_read_only = 0",
            "SET @@session.transaction_read_only = 0, @a = 1",
            "START TRANSACTION READ WRITE",
            "SET sql_mode = 'NO_BACKSLASH_ESCAPES'; SELECT 'a\\'; DELETE FROM t WHERE a = 1; -- '",
            "TRUNCATE t",
            "CREATE TABLE u (a INT)",
            "SET GLOBAL max_connections = 100",
            "KILL 1",
            "FLUSH TABLES",
            "GET_LOCK",
        ] {
            let events = app.query(&reader, 9, text);
            assert!(
                matches!(error(&events), ServiceError::Refused(Refusal::ReadOnlyProfile { .. })),
                "{server} {text}: {:?}",
                events.last()
            );
        }
        assert_eq!(app.value(&reader, 9, "SELECT COUNT(*) FROM t"), "1");
        assert_eq!(app.value(&reader, 9, "SELECT @@transaction_read_only"), "1");
        app.query(&writer, 1, "DROP DATABASE lab_read_only");
    }
}

#[test]
fn limits_and_loading_all_rows() {
    let app = app();
    let profile = direct("localhost", lab::port("MYSQL84"));
    app.save(&profile);
    let run = |text: &str, limits: Limits| {
        let command = command(&profile, 1, text);
        let request = Request { actor: Actor::User, command, limits };
        let events = app.wait(app.service.submit(request));
        let found = events.iter().find_map(|event| match event {
            EventKind::ResultEnded { result, .. } => app.service.result(*result),
            _ => None,
        });
        let result = found.unwrap_or_else(|| panic!("{events:?}"));
        (result.len(), result.is_complete())
    };
    let usual = Limits::default();
    let all = Limits { rows: None, ..usual };
    let small = Limits { rows: Some(10), ..usual };
    assert_eq!(run("SELECT n FROM lab.numbers WHERE n < 500", usual), (500, true));
    assert_eq!(run("SELECT n FROM lab.numbers WHERE n < 501", usual), (500, false));
    assert_eq!(run("SELECT n FROM lab.numbers", all), (100_000, true));
    assert_eq!(run("SELECT n FROM lab.numbers", small), (10, false));
    assert_eq!(run("(SELECT n FROM lab.numbers LIMIT 20)", small), (20, true));
    assert_eq!(run("SHOW COLLATION", small), (10, false));
}

#[test]
fn a_cancel_reaches_the_server_through_the_service() {
    let _server = ssh_server();
    let app = app();
    for profile in [direct("localhost", lab::port("MYSQL84")), through_ssh("hidden")] {
        app.save(&profile);
        app.value(&profile, 1, "SELECT 1");
        let job = app.send(command(&profile, 1, "SELECT SLEEP(60)"));
        std::thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        app.send(Command::Cancel { job });
        assert_eq!(error(&app.wait(job)), &ServiceError::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
        // At once after the run began, too.
        let job = app.send(command(&profile, 1, "SELECT SLEEP(60)"));
        app.send(Command::Cancel { job });
        assert_eq!(error(&app.wait(job)), &ServiceError::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
        assert_eq!(app.value(&profile, 1, "SELECT 7"), "7");
        app.run(Command::CloseSession { tab: TabId(1) });
    }
}

#[test]
fn a_syntax_error_is_placed_in_the_whole_text() {
    let app = app();
    let profile = direct("localhost", lab::port("MYSQL84"));
    app.save(&profile);
    let text = "SELECT 'é';\nSELECT 1 FORM t WHERE x";
    let events = app.query(&profile, 1, text);
    assert_eq!(failure(&events).position, text.find("t WHERE"));
}
