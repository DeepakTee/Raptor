//! Following foreign keys on every real server of the lab (M7-3).

use super::*;

const SERVERS: [&str; 7] = ["MYSQL80", "MYSQL84", "MYSQL97", "PG90", "PG96", "PG14", "PG18"];

/// `~` stands for the quote around a name, and `{odd}` for a text with quotes, a
/// backslash and what looks like placeholders.
const TABLES: [&str; 6] = [
    "CREATE TABLE lab_keys.parent (id INT PRIMARY KEY, code VARCHAR(40) NOT NULL UNIQUE)",
    "INSERT INTO lab_keys.parent VALUES (1, 'plain'), (2, {odd})",
    "CREATE TABLE lab_keys.pair (a INT, b VARCHAR(10), PRIMARY KEY (a, b))",
    "INSERT INTO lab_keys.pair VALUES (1, 'x'), (1, 'y'), (2, 'x')",
    "CREATE TABLE lab_keys_2.~Child Table~ (id INT PRIMARY KEY, ~parent id~ INT, \
     code VARCHAR(40), a INT, b VARCHAR(10), \
     CONSTRAINT to_parent FOREIGN KEY (~parent id~) REFERENCES lab_keys.parent (id), \
     CONSTRAINT to_code FOREIGN KEY (code) REFERENCES lab_keys.parent (code), \
     CONSTRAINT to_pair FOREIGN KEY (a, b) REFERENCES lab_keys.pair (a, b))",
    "INSERT INTO lab_keys_2.~Child Table~ VALUES (10, 1, {odd}, 1, 'y'), \
     (11, NULL, NULL, 1, NULL), (12, 1, 'plain', 2, 'x')",
];

/// Columns whose values are easy to write wrongly, with a value.
const MYSQL_KINDS: [(&str, &str); 6] = [
    ("DECIMAL(40,20)", "-12345678901234567890.12345678901234567890"),
    ("DATETIME(6)", "'2026-02-28 23:59:59.123456'"),
    ("VARBINARY(8)", "x'00FF5C27'"),
    ("BIT(12)", "b'101010101010'"),
    ("ENUM('a','it''s')", "'it''s'"),
    ("BIGINT UNSIGNED", "18446744073709551615"),
];
const POSTGRES_KINDS: [(&str, &str); 6] = [
    ("numeric(40,20)", "-12345678901234567890.12345678901234567890"),
    ("timestamptz", "'2026-02-28 23:59:59.123456+02'"),
    ("bytea", "decode('00ff5c27', 'hex')"),
    ("uuid", "'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'"),
    ("char(8)", "'it''s'"),
    ("boolean", "true"),
];

/// They all use the same schemas.
static SCHEMA: Mutex<()> = Mutex::new(());

struct Lab {
    _alone: MutexGuard<'static, ()>,
    app: App,
    profile: Profile,
    server: &'static str,
}

impl Lab {
    fn new(server: &'static str) -> Self {
        let _alone = SCHEMA.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut app = app();
        app.passwords = vec![(SecretKind::DatabasePassword, lab::ROOT.1.into())];
        let mut profile = direct("localhost", lab::port(server));
        profile.user = "root".into();
        if server.starts_with("PG") {
            (profile.engine, profile.user) = ("postgres".into(), "postgres".into());
            profile.database = Some("lab".into());
        }
        // PostgreSQL 9.0 shares no cipher with us.
        if server == "PG90" {
            profile.tls.mode = TlsChoice::Off;
        }
        app.save(&profile);
        let lab = Self { _alone, app, profile, server };
        lab.clean();
        lab.run(9, "CREATE SCHEMA lab_keys");
        lab.run(9, "CREATE SCHEMA lab_keys_2");
        for text in TABLES {
            lab.run(9, text);
        }
        lab
    }

    fn is_postgres(&self) -> bool {
        self.server.starts_with("PG")
    }

    fn clean(&self) {
        let more = if self.is_postgres() { " CASCADE" } else { "" };
        for schema in ["lab_keys_2", "lab_keys"] {
            self.run(9, &format!("DROP SCHEMA IF EXISTS {schema}{more}"));
        }
    }

    fn text(&self, text: &str) -> String {
        let (quote, odd) = match self.is_postgres() {
            true => ("\"", r"E'it''s \\ ? :x $1'"),
            false => ("`", r"'it''s \\ ? :x $1'"),
        };
        text.replace('~', quote).replace("{odd}", odd)
    }

    fn run(&self, tab: u64, text: &str) -> Vec<EventKind> {
        let text = self.text(text);
        let events = self.app.run(running::command(&self.profile, tab, &text));
        assert!(finished(&events), "{} {text}: {:?}", self.server, events.last());
        events
    }

    /// Runs a query in the first tab.
    fn query(&self, text: &str) -> ResultHandle {
        started(&self.run(1, text)).unwrap()
    }

    fn follow(
        &self,
        result: ResultHandle,
        (row, column): (u64, usize),
        way: KeyWay,
        key: Option<&str>,
    ) -> Vec<EventKind> {
        let key = key.map(|name| KeyName {
            schema: "lab_keys_2".into(),
            table: "Child Table".into(),
            name: name.into(),
        });
        self.app.run(Command::FollowKey { result, row, column, way, key })
    }

    /// The statement that was sent, and the first column of what it returned.
    fn found(&self, events: &[EventKind]) -> (String, Vec<String>) {
        assert!(finished(events), "{}: {:?}", self.server, events.last());
        let sent = events.iter().filter_map(|event| match event {
            EventKind::StatementStarted { filled, .. } => filled.clone(),
            _ => None,
        });
        let sent: Vec<_> = sent.collect();
        let [text] = &sent[..] else { panic!("{}: {} statements", self.server, sent.len()) };
        let result = self.app.service.result(started(events).unwrap()).unwrap();
        let rows = result.rows(0..99).into_iter().map(|row| match &row[0] {
            CellValue::Text(text) => text.clone(),
            other => format!("{other:?}"),
        });
        (text.clone(), rows.collect())
    }

    fn check(&self, result: ResultHandle, cell: (u64, usize), key: &str, rows: &[&str]) {
        let events = self.follow(result, cell, KeyWay::Referenced, Some(key));
        assert_eq!(self.found(&events).1, rows, "{} {key}", self.server);
    }

    fn refused(&self, result: ResultHandle, cell: (u64, usize), way: KeyWay) -> NoKey {
        let events = self.follow(result, cell, way, None);
        let sent = events.iter().any(|e| matches!(e, EventKind::StatementStarted { .. }));
        assert!(!sent, "{}", self.server);
        match events.last() {
            Some(EventKind::Failed(ServiceError::NoKey(why))) => why.clone(),
            other => panic!("{}: {other:?}", self.server),
        }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            for tab in [1, 9] {
                self.app.run(Command::CloseSession { tab: TabId(tab) });
            }
            self.clean();
        }
    }
}

fn started(events: &[EventKind]) -> Option<ResultHandle> {
    events.iter().find_map(|event| match event {
        EventKind::ResultStarted { result, .. } => Some(*result),
        _ => None,
    })
}

const CHILDREN: &str = "SELECT * FROM lab_keys_2.~Child Table~ c ORDER BY id";
use KeyWay::{Referenced, Referencing};

#[test]
fn a_value_leads_to_its_row_on_every_server() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let children = lab.query(CHILDREN);
        let events = lab.follow(children, (0, 1), Referenced, None);
        let read = events.iter().any(|e| matches!(e, EventKind::ReadingStructure { .. }));
        assert!(read, "{server}: nobody had connected, and it says so");
        let expected = "SELECT * FROM lab_keys.parent WHERE id = 1";
        assert_eq!(lab.found(&events), (expected.into(), vec!["1".into()]), "{server}");
        assert!(lab.app.service.result(children).is_some(), "the first result stays");
        lab.check(children, (0, 2), "to_code", &["2"]);
        // Either column of a key with two leads to the same row.
        for column in [3, 4] {
            let events = lab.follow(children, (0, column), Referenced, None);
            let (text, rows) = lab.found(&events);
            assert_eq!(text, "SELECT * FROM lab_keys.pair WHERE a = 1 AND b = 'y'", "{server}");
            assert_eq!(rows, ["1"]);
        }
        assert_eq!(lab.refused(children, (1, 1), Referenced), NoKey::Null, "{server}");
        assert_eq!(lab.refused(children, (1, 3), Referenced), NoKey::Null, "half of a key");
        assert_eq!(lab.refused(children, (0, 0), Referenced), NoKey::NotReferenced, "{server}");
        let part = lab.query("SELECT a, a + 0 FROM lab_keys_2.~Child Table~ ORDER BY id");
        assert_eq!(lab.refused(part, (0, 0), Referenced), NoKey::Missing(vec!["b".into()]));
        assert_eq!(lab.refused(part, (0, 1), Referenced), NoKey::NoColumn, "{server}");
    }
}

#[test]
fn a_row_leads_to_those_that_point_to_it_on_every_server() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let parents = lab.query("SELECT code, id FROM lab_keys.parent ORDER BY id");
        // Any cell of the row will do. Two keys fit, so nothing is read yet.
        let events = lab.follow(parents, (0, 1), Referencing, None);
        assert!(!events.iter().any(|e| matches!(e, EventKind::StatementStarted { .. })));
        let offers = events.iter().find_map(|event| match event {
            EventKind::Keys(offers) => Some(offers.clone()),
            _ => None,
        });
        let offers = offers.unwrap_or_else(|| panic!("{server}: {events:?}"));
        let mut names: Vec<_> = offers.iter().map(|offer| offer.key.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["to_code", "to_parent"], "{server}");
        assert_eq!(offers[0].table, ("lab_keys_2".into(), "Child Table".into()));
        let events = lab.follow(parents, (0, 1), Referencing, Some("to_parent"));
        let (text, rows) = lab.found(&events);
        assert_eq!(text, lab.text("SELECT * FROM lab_keys_2.~Child Table~ WHERE ~parent id~ = 1"));
        assert_eq!(rows, ["10", "12"], "{server}");
        let events = lab.follow(parents, (1, 0), Referencing, Some("to_code"));
        assert_eq!(lab.found(&events).1, ["10"], "{server}");

        let pairs = lab.query("SELECT * FROM lab_keys.pair ORDER BY a, b");
        for (row, expected) in [(0, &[][..]), (1, &["10"]), (2, &["12"])] {
            let events = lab.follow(pairs, (row, 0), Referencing, None);
            assert_eq!(lab.found(&events).1, expected, "{server}");
        }
        let children = lab.query(CHILDREN);
        assert_eq!(lab.refused(children, (0, 0), Referencing), NoKey::NotReferencing, "{server}");
    }
}

#[test]
fn a_value_that_could_be_another_one_is_never_followed() {
    for server in SERVERS {
        let lab = Lab::new(server);
        // `b` of another row than `a`.
        let joined = lab.query(
            "SELECT c.a, d.b, c.~parent id~ FROM lab_keys_2.~Child Table~ c \
             JOIN lab_keys_2.~Child Table~ d ON d.id = c.id + 2 ORDER BY c.id",
        );
        let why = lab.refused(joined, (0, 0), Referenced);
        if lab.is_postgres() {
            assert_eq!(why, NoKey::SeveralRows, "{server}");
        } else {
            assert_eq!(why, NoKey::Missing(vec!["b".into()]), "{server}");
        }
        lab.check(joined, (0, 2), "to_parent", &["1"]);

        // MySQL calls the second column `parent id`, although it holds the ids.
        let renamed = lab.query(
            "SELECT x.~parent id~ FROM (SELECT id AS ~parent id~ FROM lab_keys_2.~Child Table~) x \
             ORDER BY 1",
        );
        let expected = if lab.is_postgres() { NoKey::NotReferenced } else { NoKey::Uncertain };
        assert_eq!(lab.refused(renamed, (0, 0), Referenced), expected, "{server}");

        lab.run(
            9,
            "CREATE VIEW lab_keys.seen AS SELECT ~parent id~ AS p FROM lab_keys_2.~Child Table~",
        );
        // This tab reads the schema again, which knows the view then.
        lab.app.refresh(&lab.profile, IntrospectScope::AllSchemas);
        let view = lab.query("SELECT p FROM lab_keys.seen WHERE p IS NOT NULL");
        assert_eq!(lab.refused(view, (0, 0), Referenced), NoKey::View, "{server}");

        // A temporary table with the name of the table that the key means.
        let children = lab.query(CHILDREN);
        if !lab.is_postgres() {
            lab.run(1, "CREATE TEMPORARY TABLE lab_keys.parent (id INT)");
            assert_eq!(lab.refused(children, (0, 1), Referenced), NoKey::Uncertain, "{server}");
            lab.run(1, "DROP TEMPORARY TABLE lab_keys.parent");
            lab.check(children, (0, 1), "to_parent", &["1"]);
        }
    }
}

#[test]
fn rows_of_an_open_transaction_are_found_and_stay_safe() {
    for server in SERVERS {
        let lab = Lab::new(server);
        lab.run(1, "BEGIN");
        lab.run(1, "INSERT INTO lab_keys.parent VALUES (3, 'new')");
        lab.run(1, "INSERT INTO lab_keys_2.~Child Table~ VALUES (13, 3, NULL, NULL, NULL)");
        let children = lab.query("SELECT ~parent id~ FROM lab_keys_2.~Child Table~ WHERE id = 13");
        lab.check(children, (0, 0), "to_parent", &["3"]);
        let events = lab.follow(children, (0, 0), Referenced, None);
        let open = events.iter().any(|event| {
            matches!(event, EventKind::StatementFinished { summary, .. } if summary.in_transaction)
        });
        assert!(open, "{server}: it is still open");
        if lab.is_postgres() {
            // An error would end the transaction, and lose what the user has done.
            lab.run(1, "ALTER TABLE lab_keys.parent RENAME TO moved");
            let events = lab.follow(children, (0, 0), Referenced, None);
            assert!(matches!(failure(&events).code.as_deref(), Some("42P01")), "{server}");
            let kept = lab.app.value(&lab.profile, 1, "SELECT count(*) FROM lab_keys.moved");
            assert_eq!(kept, "3", "{server}");
        }
        lab.run(1, "ROLLBACK");
        let count = lab.app.value(&lab.profile, 1, "SELECT count(*) FROM lab_keys.parent");
        assert_eq!(count, "2", "{server}");
    }
}

#[test]
fn values_of_every_kind_find_their_row() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let kinds = if lab.is_postgres() { POSTGRES_KINDS } else { MYSQL_KINDS };
        for (at, (kind, value)) in kinds.into_iter().enumerate() {
            lab.run(9, &format!("CREATE TABLE lab_keys.k{at} (v {kind} PRIMARY KEY, n INT)"));
            lab.run(9, &format!("INSERT INTO lab_keys.k{at} VALUES ({value}, {at})"));
            lab.run(
                9,
                &format!(
                    "CREATE TABLE lab_keys_2.c{at} (v {kind}, \
                     CONSTRAINT to_k{at} FOREIGN KEY (v) REFERENCES lab_keys.k{at} (v))"
                ),
            );
            lab.run(9, &format!("INSERT INTO lab_keys_2.c{at} VALUES ({value})"));
        }
        lab.app.refresh(&lab.profile, IntrospectScope::AllSchemas);
        for (at, (kind, _)) in kinds.into_iter().enumerate() {
            let result = lab.query(&format!("SELECT v FROM lab_keys_2.c{at}"));
            let events = lab.follow(result, (0, 0), Referenced, None);
            let (text, rows) = lab.found(&events);
            assert_eq!(rows.len(), 1, "{server} {kind}: {text}");
        }
    }
}
