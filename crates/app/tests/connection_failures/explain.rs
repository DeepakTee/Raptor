//! Plans on every real server of the lab (M6-3). Above all: a plan never writes.

use raptor_app::{NoPlan, Plan, PlanStep};

use super::*;

const SERVERS: [&str; 7] = ["MYSQL80", "MYSQL84", "MYSQL97", "PG90", "PG96", "PG14", "PG18"];

/// Two tables, a log that must stay empty, a function that writes to it, and
/// views that hide the function. Everything has `lab_explain` in front of it.
const MYSQL: [&str; 9] = [
    "CREATE TABLE lab_explain.t (id INT PRIMARY KEY, a INT, b VARCHAR(20), KEY by_a (a))",
    "INSERT INTO lab_explain.t VALUES (1, 1, 'x'), (2, 2, 'y'), (3, 3, 'z')",
    "CREATE TABLE lab_explain.u (id INT PRIMARY KEY, t_id INT)",
    "INSERT INTO lab_explain.u VALUES (1, 1), (2, 2)",
    "CREATE TABLE lab_explain.log (a INT)",
    "CREATE FUNCTION lab_explain.wipe(x INT) RETURNS INT DETERMINISTIC MODIFIES SQL DATA \
     BEGIN INSERT INTO lab_explain.log VALUES (x); RETURN x; END",
    "CREATE FUNCTION lab_explain.same(x INT) RETURNS INT DETERMINISTIC NO SQL RETURN x",
    "CREATE VIEW lab_explain.hiding AS SELECT lab_explain.wipe(1) AS a LIMIT 1",
    "CREATE VIEW lab_explain.harmless AS SELECT id AS a FROM lab_explain.t",
];
const POSTGRES: [&str; 10] = [
    "CREATE TABLE lab_explain.t (id int PRIMARY KEY, a int, b varchar(20))",
    "CREATE INDEX by_a ON lab_explain.t (a)",
    "INSERT INTO lab_explain.t VALUES (1, 1, 'x'), (2, 2, 'y'), (3, 3, 'z')",
    "CREATE TABLE lab_explain.u (id int PRIMARY KEY, t_id int)",
    "INSERT INTO lab_explain.u VALUES (1, 1), (2, 2)",
    "CREATE TABLE lab_explain.log (a int)",
    "CREATE FUNCTION lab_explain.wipe(x int) RETURNS int LANGUAGE plpgsql AS \
     $$ BEGIN INSERT INTO lab_explain.log VALUES (x); RETURN x; END $$; \
     CREATE FUNCTION lab_explain.calm(x int) RETURNS int LANGUAGE plpgsql IMMUTABLE AS \
     $$ BEGIN RETURN lab_explain.wipe(x); END $$",
    "CREATE FUNCTION lab_explain.same(x int) RETURNS int LANGUAGE sql IMMUTABLE AS 'SELECT $1'",
    "CREATE VIEW lab_explain.hiding AS SELECT a FROM lab_explain.t WHERE a = lab_explain.calm(1)",
    "CREATE VIEW lab_explain.harmless AS SELECT id AS a FROM lab_explain.t",
];

/// They all use one schema.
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
        let postgres = server.starts_with("PG");
        if postgres {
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
        lab.run("CREATE SCHEMA lab_explain");
        for text in if postgres { &POSTGRES[..] } else { &MYSQL } {
            // The function holds semicolons.
            let mysql = |text: &str| format!("DELIMITER $$\n{text}$$");
            lab.run(&if postgres { (*text).to_owned() } else { mysql(text) });
        }
        lab
    }

    fn is_postgres(&self) -> bool {
        self.server.starts_with("PG")
    }

    fn clean(&self) {
        let more = if self.is_postgres() { " CASCADE" } else { "" };
        self.run(&format!("DROP SCHEMA IF EXISTS lab_explain{more}"));
    }

    fn send(&self, command: Command) -> Vec<EventKind> {
        self.app.run(command)
    }

    /// In a tab of its own.
    fn run(&self, text: &str) {
        let events = self.send(running::command(&self.profile, 9, text));
        assert!(finished(&events), "{} {text}: {:?}", self.server, events.last());
    }

    fn explain(&self, text: &str, measured: bool) -> Vec<EventKind> {
        self.explain_as(&self.profile, text, measured)
    }

    fn explain_as(&self, profile: &Profile, text: &str, measured: bool) -> Vec<EventKind> {
        self.explain_after(profile, text, measured, &[])
    }

    /// Explains after the user has agreed to these texts.
    fn explain_after(
        &self,
        profile: &Profile,
        text: &str,
        measured: bool,
        approved: &[&str],
    ) -> Vec<EventKind> {
        self.send(Command::Explain {
            tab: TabId(1),
            profile: id(profile),
            current_schema: None,
            text: text.into(),
            part: RunPart::All,
            values: Vec::new(),
            measured,
            approved: approved.iter().map(|text| text.to_string()).collect(),
        })
    }

    fn plan(&self, text: &str, measured: bool) -> Plan {
        let events = self.explain(text, measured);
        assert!(finished(&events), "{} {text}: {:?}", self.server, events.last());
        let (plan, answer) = answer(&events).unwrap();
        plan.unwrap_or_else(|| panic!("{} {text}: {answer}", self.server))
    }

    /// Everything that a write would change.
    fn contents(&self) -> String {
        let count = |table: &str| {
            let sum = if table == "log" { "a" } else { "id" };
            let value = |what: &str| {
                let text = format!("SELECT {what} FROM lab_explain.{table}");
                self.app.value(&self.profile, 9, &text)
            };
            format!("{} {}", value("count(*)"), value(&format!("coalesce(sum({sum}), 0)")))
        };
        let text = "SELECT count(*) FROM information_schema.tables \
                    WHERE table_schema = 'lab_explain'";
        let tables = self.app.value(&self.profile, 9, text);
        format!("{} {} {} {tables}", count("t"), count("u"), count("log"))
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.clean();
        }
    }
}

fn answer(events: &[EventKind]) -> Option<(Option<Plan>, String)> {
    events.iter().find_map(|event| match event {
        EventKind::Explained { plan, text, .. } => Some((plan.clone(), text.clone())),
        _ => None,
    })
}

fn all(plan: &Plan) -> Vec<&PlanStep> {
    let mut steps: Vec<_> = plan.steps.iter().collect();
    let mut at = 0;
    while let Some(step) = steps.get(at) {
        steps.extend(&step.steps);
        at += 1;
    }
    steps
}

fn session(events: &[EventKind]) -> Option<TabSession> {
    events.iter().rev().find_map(|event| match event {
        EventKind::SessionChanged { state, .. } => Some(state.clone()),
        _ => None,
    })
}

#[test]
fn plain_explain_changes_nothing_whatever_the_statement() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let before = lab.contents();
        let mut own = vec![
            // These have a plan, and it does not run them.
            "SELECT * FROM lab_explain.t",
            "DELETE FROM lab_explain.t",
            "UPDATE lab_explain.t SET id = id + 100",
            "INSERT INTO lab_explain.u (id, t_id) VALUES (7, 7)",
            "INSERT INTO lab_explain.u SELECT id + 50, a FROM lab_explain.t",
            "EXPLAIN DELETE FROM lab_explain.u",
            "EXPLAIN ANALYZE DELETE FROM lab_explain.u",
            "/* EXPLAIN */ EXPLAIN /* x */ ANALYZE DELETE FROM lab_explain.u -- y",
            "SELECT * FROM lab_explain.t FOR UPDATE",
        ];
        own.extend(match lab.is_postgres() {
            false => &[
                "REPLACE INTO lab_explain.u VALUES (1, 9)",
                "EXPLAIN ANALYZE FORMAT=TREE UPDATE lab_explain.u SET id = id + 9",
                "/*!80000 DELETE FROM lab_explain.u */",
                "DELETE /*!80000 FROM */ lab_explain.u",
                "WITH x AS (SELECT 1 a) DELETE FROM lab_explain.u WHERE id IN (SELECT a FROM x)",
                "UPDATE lab_explain.t t JOIN lab_explain.u u ON u.t_id = t.id SET t.id = 90",
                "TABLE lab_explain.t",
            ][..],
            true => &[
                "EXPLAIN (ANALYZE, VERBOSE) DELETE FROM lab_explain.u",
                "EXPLAIN (ANALYZE true) UPDATE lab_explain.u SET id = 9",
                "CREATE TABLE lab_explain.copy AS SELECT * FROM lab_explain.t",
                "SELECT * INTO lab_explain.copy FROM lab_explain.t",
                "DECLARE c CURSOR FOR SELECT * FROM lab_explain.t",
            ],
        });
        if matches!(server, "PG96" | "PG14" | "PG18") {
            own.push("WITH d AS (DELETE FROM lab_explain.u RETURNING *) SELECT * FROM d");
            own.push(
                "INSERT INTO lab_explain.u VALUES (1, 5) ON CONFLICT (id) DO UPDATE SET t_id = 5",
            );
        }
        for text in own {
            let plan = lab.plan(text, false);
            assert!(!plan.steps.is_empty(), "{server} {text}");
            assert!(all(&plan).iter().all(|step| step.measured.is_none()), "{server} {text}");
            assert_eq!(lab.contents(), before, "{server} {text}");
        }
        // These are not sent, or the server refuses them.
        for text in [
            "SELECT lab_explain.wipe(5)",
            "SELECT * FROM (SELECT lab_explain.wipe(5) AS a LIMIT 1) x",
            "EXPLAIN SELECT lab_explain.wipe(5)",
            "SELECT 1; DELETE FROM lab_explain.u",
            "EXPLAIN SELECT 1; DELETE FROM lab_explain.u",
            "SELECT 1 /*! ; DELETE FROM lab_explain.u */ + 1",
            "EXPLAIN /*!80000 ANALYZE */ DELETE FROM lab_explain.u, x",
            "/*!80000 ANALYZE */ DELETE FROM lab_explain.u",
            "DROP TABLE lab_explain.u",
            "TRUNCATE lab_explain.u",
            "CREATE TABLE lab_explain.more (a int)",
            "CREATE INDEX i ON lab_explain.u (t_id)",
            "ALTER TABLE lab_explain.u ADD x int",
            "EXPLAIN ANALYZE DROP TABLE lab_explain.u",
            "CALL lab_explain.wipe(1)",
            "DO lab_explain.wipe(1)",
            "SET @a = lab_explain.wipe(1)",
            "PREPARE p AS DELETE FROM lab_explain.u",
            "EXECUTE p",
            "GRANT ALL ON lab_explain.u TO app",
            "COMMIT",
            // MySQL and PostgreSQL would run what the view hides.
            "SELECT * FROM lab_explain.t WHERE id = (SELECT a FROM lab_explain.hiding)",
            "SELECT * FROM lab_explain.hiding",
            "UPDATE lab_explain.t SET a = 9 WHERE id = (SELECT a FROM lab_explain.hiding)",
        ] {
            // An executable comment is only a comment in PostgreSQL.
            if !(lab.is_postgres() && text.contains("/*!")) {
                let events = lab.explain(text, false);
                assert!(!finished(&events), "{server} {text}");
                assert_eq!(answer(&events), None, "{server} {text}");
            }
            assert_eq!(lab.contents(), before, "{server} {text}");
        }
        // The session is as it was: it can write.
        let insert = "INSERT INTO lab_explain.u VALUES (77, 1)";
        let events = lab.send(running::command(&lab.profile, 1, insert));
        assert!(finished(&events), "{server}: {:?}", events.last());
    }
}

#[test]
fn an_open_transaction_stays_open_and_keeps_its_rows() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let run = |text: &str| lab.send(running::command(&lab.profile, 1, text));
        let begun = run("START TRANSACTION; INSERT INTO lab_explain.u VALUES (50, 50)");
        assert!(finished(&begun), "{server}: {:?}", begun.last());
        assert!(!all(&lab.plan("SELECT * FROM lab_explain.u", false)).is_empty());
        assert!(!all(&lab.plan("DELETE FROM lab_explain.u", false)).is_empty());
        // What fails leaves it open, too.
        for text in [
            "SELECT * FROM lab_explain.nothing",
            "SELECT * FROM lab_explain.t WHERE id = (SELECT a FROM lab_explain.hiding)",
        ] {
            let events = lab.explain(text, false);
            assert!(!finished(&events), "{server} {text}");
            assert!(session(&events).is_none_or(|state| state.in_transaction), "{server} {text}");
        }
        let ended = run("INSERT INTO lab_explain.u VALUES (51, 51); COMMIT");
        assert!(finished(&ended), "{server}: {:?}", ended.last());
        assert!(!session(&ended).unwrap().in_transaction, "{server}");
        assert!(lab.contents().contains("4 104"), "{server}: {}", lab.contents());
    }
}

#[test]
fn a_plan_leaves_no_transaction_behind() {
    for server in SERVERS {
        let lab = Lab::new(server);
        for text in ["SELECT * FROM lab_explain.u", "DELETE FROM lab_explain.u", "SELECT * FROM x"]
        {
            let events = lab.explain(text, false);
            assert!(session(&events).is_none_or(|state| !state.in_transaction), "{server} {text}");
        }
        if !lab.is_postgres() {
            // Neither without autocommit, nor does it end `LOCK TABLES`.
            let run = |text: &str| lab.send(running::command(&lab.profile, 1, text));
            run("SET autocommit = 0; COMMIT");
            let events = lab.explain("SELECT * FROM lab_explain.u", false);
            assert!(finished(&events) && session(&events).is_none(), "{server}: {events:?}");
            run("SET autocommit = 1; LOCK TABLES lab_explain.u WRITE");
            lab.plan("SELECT * FROM lab_explain.u", false);
            let events = run("SELECT * FROM lab_explain.t");
            assert_eq!(failure(&events).code.as_deref(), Some("1100"), "{server}");
            run("UNLOCK TABLES");
        }
    }
}

#[test]
fn a_read_only_profile_gets_plans_of_reads_only() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let mut reader = lab.profile.clone();
        (reader.id, reader.read_only) = ("reader".into(), true);
        lab.app.save(&reader);
        let before = lab.contents();
        let read = "SELECT * FROM lab_explain.t";
        for measured in [false, true] {
            let events = lab.explain_as(&reader, read, measured);
            assert!(finished(&events), "{server}: {:?}", events.last());
            for text in [
                "DELETE FROM lab_explain.u",
                "EXPLAIN DELETE FROM lab_explain.u",
                "INSERT INTO lab_explain.u VALUES (9, 9)",
                "SELECT * FROM lab_explain.t FOR UPDATE",
                "SELECT lab_explain.wipe(1)",
                "SELECT * FROM lab_explain.hiding, lab_explain.t WHERE id = lab_explain.wipe(1)",
            ] {
                let events = lab.explain_as(&reader, text, measured);
                let refused = matches!(
                    events.last(),
                    Some(EventKind::Failed(ServiceError::Refused(Refusal::ReadOnlyProfile { .. })))
                );
                assert!(refused, "{server} {text}: {:?}", events.last());
            }
        }
        // The function in the view is stopped by the server.
        let hidden = "SELECT * FROM lab_explain.t WHERE id = (SELECT a FROM lab_explain.hiding)";
        for measured in [false, true] {
            assert!(!finished(&lab.explain_as(&reader, hidden, measured)), "{server}");
        }
        assert_eq!(lab.contents(), before, "{server}");
    }
}

#[test]
fn the_tree_says_what_matters() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let plan = lab.plan("SELECT b FROM lab_explain.t WHERE b LIKE 'x%' ORDER BY b", false);
        let steps = all(&plan);
        let scan = steps.iter().find(|step| step.full_scan);
        let scan = scan.unwrap_or_else(|| panic!("{server}: no full scan"));
        assert_eq!(scan.object.as_deref(), Some("t"), "{server}");
        assert!(scan.rows.is_some_and(|rows| rows > 0.0), "{server}");
        assert!(scan.cost.is_some_and(|cost| cost > 0.0), "{server}");
        assert_eq!(steps.iter().filter(|step| step.most_expensive).count(), 1, "{server}");

        // The planner of PostgreSQL prefers a scan for three rows.
        if lab.is_postgres() {
            let run = |text: &str| lab.send(running::command(&lab.profile, 1, text));
            run("SET enable_seqscan = off; SET enable_bitmapscan = off");
        }
        let plan = lab.plan("SELECT b FROM lab_explain.t WHERE a = 2", false);
        let steps = all(&plan);
        assert!(steps.iter().any(|step| step.index.as_deref() == Some("by_a")), "{server}");
        assert!(!steps.iter().any(|step| step.full_scan), "{server}");

        // On 9.7 too, whose newer JSON says nothing about a write.
        let plan = lab.plan("DELETE FROM lab_explain.t WHERE a = 2", false);
        let named = |step: &&PlanStep| step.object.as_deref() == Some("t");
        assert!(all(&plan).iter().any(named), "{server}");
        if server == "MYSQL97" {
            let text = "SELECT @@SESSION.explain_json_format_version";
            let version = lab.app.value(&lab.profile, 1, text);
            assert_eq!(version, "2");
        }

        let text = "SELECT count(*) FROM lab_explain.t t JOIN lab_explain.u u ON u.t_id = t.id";
        let plan = lab.plan(text, true);
        let steps = all(&plan);
        assert!(steps.len() > 2, "{server}");
        let real = |step: &&PlanStep| step.measured.and_then(|m| m.rows) == Some(2.0);
        assert!(steps.iter().any(real), "{server}");
        assert!(steps.iter().any(|s| s.measured.and_then(|m| m.time).is_some()), "{server}");
    }
}

#[test]
fn explain_and_run_really_runs_and_is_in_the_history() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let refusal = |text: &str| match lab.explain(text, true).pop() {
            Some(EventKind::Failed(ServiceError::Refused(refusal))) => refusal,
            other => panic!("{server} {text}: {other:?}"),
        };
        let all_rows = refusal("DELETE FROM lab_explain.u");
        if lab.is_postgres() {
            assert!(matches!(all_rows, Refusal::NeedsConfirmation { .. }), "{server}");
            lab.plan("DELETE FROM lab_explain.u WHERE id = 1", true);
            assert!(lab.contents().contains(" 1 2 "), "{server}: {}", lab.contents());
        } else {
            let expected = |refusal: &Refusal| {
                matches!(refusal, Refusal::NoPlan { why: NoPlan::MeasuresQueries, .. })
            };
            assert!(expected(&all_rows), "{server}");
            assert!(expected(&refusal("DELETE FROM lab_explain.u WHERE id = 1")), "{server}");
        }
        lab.plan("SELECT 41 + 1", true);
        lab.plan("SELECT 41 + 2", false);
        let start = Instant::now();
        // It is written in the background.
        let history = loop {
            let events = lab.send(Command::ListHistory);
            let runs = events.into_iter().find_map(|event| match event {
                EventKind::History(runs) => Some(runs),
                _ => None,
            });
            let runs: Vec<_> = runs.unwrap().into_iter().map(|run| run.statement).collect();
            if runs.iter().any(|text| text.contains("41 + 1")) {
                break runs;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
        };
        assert!(history.iter().any(|t| t.starts_with("EXPLAIN") && t.contains("41 + 1")));
        assert!(!history.iter().any(|text| text.contains("41 + 2")), "{server}");
    }
}

#[test]
fn an_error_points_into_the_users_text() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let text = "SELECT 'é';\nEXPLAIN SELECT id, , 2 FROM lab_explain.t";
        let start = text.find("EXPLAIN").unwrap();
        for measured in [false, true] {
            let events = lab.send(Command::Explain {
                tab: TabId(1),
                profile: id(&lab.profile),
                current_schema: None,
                text: text.into(),
                part: RunPart::At(start + 3),
                values: Vec::new(),
                measured,
                approved: Vec::new(),
            });
            assert_eq!(failure(&events).position, text.find(", 2"), "{server}");
        }
    }
}

fn asks(events: &[EventKind]) -> Option<&str> {
    match events.last() {
        Some(EventKind::Failed(ServiceError::Refused(Refusal::MayRunFunctions {
            text, ..
        }))) => Some(text),
        _ => None,
    }
}

#[test]
fn unknown_functions_are_explained_only_after_a_yes_and_change_nothing() {
    for server in SERVERS {
        let lab = Lab::new(server);
        let before = lab.contents();
        let same = "SELECT * FROM lab_explain.t WHERE id = lab_explain.same(1)";
        let events = lab.explain(same, false);
        assert_eq!(asks(&events), Some(same), "{server}: {:?}", events.last());
        assert_eq!(answer(&events), None, "{server}: nothing was sent");
        let events = lab.explain_after(&lab.profile, same, false, &[same]);
        assert!(finished(&events), "{server}: {:?}", events.last());
        assert!(answer(&events).unwrap().0.is_some(), "{server}");
        // The yes was for another text.
        let other = "SELECT * FROM lab_explain.t WHERE id = lab_explain.same(2)";
        let events = lab.explain_after(&lab.profile, other, false, &[same]);
        assert_eq!(asks(&events), Some(other), "{server}");

        // These try to write while the server plans.
        let mut writing = vec![
            "SELECT lab_explain.wipe(5)",
            "SELECT * FROM lab_explain.t WHERE id = lab_explain.wipe(5)",
            "SELECT * FROM (SELECT lab_explain.wipe(5) AS a LIMIT 1) x",
            "SELECT * FROM lab_explain.t WHERE id = (SELECT a FROM lab_explain.hiding) \
             AND a = lab_explain.same(1)",
        ];
        let update = "UPDATE lab_explain.t SET a = 9 WHERE id = lab_explain.wipe(1)";
        if lab.is_postgres() {
            writing.push("SELECT * FROM lab_explain.t WHERE id = lab_explain.calm(5)");
            writing.push(update);
        } else {
            // MySQL plans no write where nothing can be written.
            let events = lab.explain_after(&lab.profile, update, false, &[update]);
            assert_eq!(why(&events), Some(NoPlan::MayRun), "{server}");
        }
        for text in writing {
            assert_eq!(asks(&lab.explain(text, false)), Some(text), "{server}");
            let events = lab.explain_after(&lab.profile, text, false, &[text]);
            let ended = matches!(
                events.last(),
                Some(EventKind::Finished { .. } | EventKind::Failed(ServiceError::Database(_)))
            );
            assert!(ended, "{server} {text}: {:?}", events.last());
            assert_eq!(lab.contents(), before, "{server} {text}");
        }

        // In an open transaction only PostgreSQL can be kept from writing.
        let run = |text: &str| lab.send(running::command(&lab.profile, 1, text));
        assert!(finished(&run("START TRANSACTION; INSERT INTO lab_explain.u VALUES (50, 50)")));
        let events = lab.explain_after(&lab.profile, same, false, &[same]);
        if lab.is_postgres() {
            assert!(finished(&events), "{server}: {:?}", events.last());
        } else {
            assert_eq!(why(&events), Some(NoPlan::MayRun), "{server}: {:?}", events.last());
        }
        assert!(finished(&run("ROLLBACK")), "{server}");
        assert_eq!(lab.contents(), before, "{server}");

        let mut reader = lab.profile.clone();
        (reader.id, reader.read_only) = ("reader".into(), true);
        lab.app.save(&reader);
        let events = lab.explain_after(&reader, same, false, &[same]);
        let refused = matches!(
            events.last(),
            Some(EventKind::Failed(ServiceError::Refused(Refusal::ReadOnlyProfile { .. })))
        );
        assert!(refused, "{server}: {:?}", events.last());
        // The session can still write.
        assert!(finished(&run("INSERT INTO lab_explain.u VALUES (77, 1)")), "{server}");
    }
}

fn why(events: &[EventKind]) -> Option<NoPlan> {
    match events.last() {
        Some(EventKind::Failed(ServiceError::Refused(Refusal::NoPlan { why, .. }))) => Some(*why),
        _ => None,
    }
}
