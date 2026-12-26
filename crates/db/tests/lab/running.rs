//! Running, limits and cancelling (M4-1).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use raptor_db::{
    Canceller, DbError, Direct, Engine, ErrorKind, HostPort, Limits, ResultPart, RowBatch,
    RowLimitUse, RunId, RunSummary, Session, Statement, StopReason, Transport, block_on,
    mysql::MySqlEngine, sleep, spawn,
};

use crate::{
    lab,
    sessions::{VERSIONS, connect, login, spec, value},
};

/// What a run has sent, and how it ended.
struct Ran {
    parts: Vec<ResultPart>,
    result: Result<RunSummary, DbError>,
}

impl Ran {
    fn rows(&self) -> usize {
        self.batches().map(RowBatch::len).sum()
    }

    fn batches(&self) -> impl Iterator<Item = &RowBatch> {
        self.parts.iter().filter_map(|part| match part {
            ResultPart::Rows(rows) => Some(rows),
            _ => None,
        })
    }

    fn ends(&self) -> Vec<StopReason> {
        let end = |part: &ResultPart| match part {
            ResultPart::End(why) => Some(*why),
            _ => None,
        };
        self.parts.iter().filter_map(end).collect()
    }

    fn error(&self) -> &DbError {
        self.result.as_ref().unwrap_err()
    }
}

const EVERYTHING: Limits = Limits { rows: None, bytes: u64::MAX, time: None };

fn rows(rows: u64) -> Limits {
    Limits { rows: Some(rows), ..EVERYTHING }
}

fn statement(run: u64, text: &str) -> Statement {
    Statement { run: RunId(run), text: text.into(), row_limit: Default::default(), counted: false }
}

async fn run_async(session: &mut dyn Session, statement: Statement, limits: Limits) -> Ran {
    let (sender, receiver) = async_channel::bounded(4);
    let reading = spawn(async move {
        let mut parts = Vec::new();
        while let Ok(part) = receiver.recv().await {
            parts.push(part);
        }
        parts
    });
    let result = session.run(statement, limits, sender).await;
    Ran { parts: reading.await.unwrap(), result }
}

fn run(session: &mut dyn Session, text: &str, limits: Limits) -> Ran {
    block_on(run_async(session, statement(1, text), limits))
}

/// Cancels a run after a while, and says how long the cancel took.
fn cancel_later(
    canceller: Arc<dyn Canceller>,
    run: u64,
    after: Duration,
) -> raptor_db::Task<(Result<(), DbError>, Duration)> {
    spawn(async move {
        sleep(after).await;
        let start = Instant::now();
        (canceller.cancel(RunId(run)).await, start.elapsed())
    })
}

#[test]
fn a_limit_hides_the_row_that_shows_there_are_more() {
    for server in VERSIONS {
        let mut session = connect(server, &spec()).unwrap();
        for (count, shown, end) in [
            (499, 499, StopReason::Complete),
            (500, 500, StopReason::Complete),
            (501, 500, StopReason::RowLimit),
            (5000, 500, StopReason::RowLimit),
        ] {
            let text = format!("SELECT n FROM lab.numbers WHERE n < {count} ORDER BY n");
            let ran = run(&mut *session, &text, rows(500));
            assert_eq!((ran.rows(), ran.ends()), (shown, vec![end]), "{server} {count}");
            assert_eq!(ran.result.unwrap().stopped, end);
        }
        // Its own limit wins, whatever it is.
        for count in [501, 1000] {
            let text = format!("SELECT n FROM lab.numbers LIMIT {count}");
            let mut own = statement(1, &text);
            own.row_limit = RowLimitUse::Ignore;
            let ran = block_on(run_async(&mut *session, own, rows(500)));
            assert_eq!((ran.rows(), ran.ends()), (count, vec![StopReason::Complete]));
        }
        let ran = run(&mut *session, "SELECT n FROM lab.numbers", rows(0));
        assert_eq!((ran.rows(), ran.ends()), (0, vec![StopReason::RowLimit]));
        assert_eq!(run(&mut *session, "SELECT n FROM lab.numbers", EVERYTHING).rows(), 100_000);
    }
}

#[test]
fn the_limit_is_set_only_when_it_changes() {
    let mut session = connect("MYSQL84", &login(lab::ROOT)).unwrap();
    let count = |session: &mut dyn Session| -> u64 {
        let text = "SHOW SESSION STATUS LIKE 'Com_set_option'";
        let ran = run(session, text, rows(500));
        let first = ran.batches().next().unwrap().value(0, 1).unwrap().to_vec();
        String::from_utf8(first).unwrap().parse().unwrap()
    };
    let before = count(&mut *session);
    assert_eq!(count(&mut *session), before);
    // A write before, and its count is still there.
    run(&mut *session, "CREATE TEMPORARY TABLE lab.t2 SELECT 1 AS a UNION SELECT 2", rows(500));
    let ran = run(&mut *session, "SELECT ROW_COUNT()", rows(500));
    assert_eq!(ran.batches().next().unwrap().value(0, 0), Some(&b"2"[..]));
}

#[test]
fn a_limit_that_the_server_ignores_is_kept_here() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    run(&mut *session, "SELECT 1", rows(500));
    run(&mut *session, "SET SESSION sql_select_limit = DEFAULT", rows(500));
    let ran = run(&mut *session, "SELECT n FROM lab.numbers", rows(500));
    assert_eq!((ran.rows(), ran.ends()), (500, vec![StopReason::RowLimit]));
    assert_eq!(value(&mut *session, "SELECT 7"), "7");
}

#[test]
fn a_cancel_stops_a_sleep_within_a_second() {
    for server in VERSIONS {
        let mut session = connect(server, &spec()).unwrap();
        for text in ["SELECT SLEEP(60)", "DO SLEEP(60)", "SELECT SLEEP(60) FROM lab.numbers"] {
            let cancel = cancel_later(session.canceller(), 1, Duration::from_millis(100));
            let ran = run(&mut *session, text, rows(500));
            let (result, taken) = block_on(cancel).unwrap();
            result.unwrap();
            assert!(taken < Duration::from_secs(1), "{server} {taken:?}");
            if text.starts_with("SELECT") {
                assert_eq!(ran.error().kind, ErrorKind::Cancelled, "{server} {text}");
                assert_eq!(ran.rows(), 0);
            }
            assert_eq!(value(&mut *session, "SELECT 1"), "1");
        }
    }
}

#[test]
fn a_cancel_stops_a_large_result() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let cancel = cancel_later(session.canceller(), 1, Duration::from_millis(150));
    let text = "SELECT a.n, b.n FROM lab.numbers a JOIN lab.numbers b";
    let ran = run(&mut *session, text, EVERYTHING);
    let (result, taken) = block_on(cancel).unwrap();
    result.unwrap();
    assert_eq!(ran.error().kind, ErrorKind::Cancelled);
    assert!(ran.rows() > 0 && ran.ends().is_empty(), "what came before is kept");
    // What the network still holds is read. Without optimization that is slow.
    assert!(taken < Duration::from_secs(5), "{taken:?}");
    assert_eq!(value(&mut *session, "SELECT 1"), "1");
}

#[test]
fn a_cancel_for_another_run_does_nothing() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let canceller = session.canceller();
    block_on(canceller.cancel(RunId(1))).unwrap();
    let cancel = cancel_later(canceller.clone(), 1, Duration::from_millis(50));
    let slow = statement(2, "SELECT SLEEP(0.3)");
    let ran = block_on(run_async(&mut *session, slow, rows(500)));
    assert_eq!(ran.rows(), 1);
    block_on(cancel).unwrap().0.unwrap();
    drop(session);
    block_on(canceller.cancel(RunId(2))).unwrap();
}

/// The statement ends at about the time that the cancel arrives.
fn race(server: &str, times: u64) {
    let mut session = connect(server, &spec()).unwrap();
    let canceller = session.canceller();
    let (mut finished, mut cancelled) = (0, 0);
    // How long a cancel needs to arrive, so that both happen often.
    let start = Instant::now();
    drop(connect(server, &spec()).unwrap());
    let usual = start.elapsed().as_micros() as u64;
    for id in 1..=times {
        let pause = usual * (id % 100) / 50;
        let text = format!("SELECT SLEEP({}) + n FROM lab.numbers LIMIT 1", pause as f64 / 1e6);
        let cancel = cancel_later(canceller.clone(), id, Duration::ZERO);
        let ran = block_on(run_async(&mut *session, statement(id, &text), rows(500)));
        match &ran.result {
            Ok(_) => finished += 1,
            Err(error) if error.kind == ErrorKind::Cancelled => cancelled += 1,
            Err(error) => panic!("{server} {id}: {error}"),
        }
        // At once, while a late `KILL` could still arrive.
        let next = block_on(run_async(&mut *session, statement(0, "SELECT 7"), rows(500)));
        assert!(next.result.is_ok(), "{server} {id}: {}", next.error());
        assert_eq!(next.batches().next().unwrap().value(0, 0), Some(&b"7"[..]));
        block_on(cancel).unwrap().0.unwrap();
    }
    println!("{server}: {finished} finished, {cancelled} cancelled");
    assert!(finished > 0 && cancelled > 0, "{server}: {finished} and {cancelled}, no race");
}

#[test]
fn a_thousand_cancel_races_on_8_0() {
    race("MYSQL80", 1000);
}

#[test]
fn a_thousand_cancel_races_on_8_4() {
    race("MYSQL84", 1000);
}

#[test]
fn a_thousand_cancel_races_on_9_7() {
    race("MYSQL97", 1000);
}

#[test]
fn at_the_memory_cap_the_result_ends_and_the_session_lives() {
    for server in VERSIONS {
        let mut session = connect(server, &spec()).unwrap();
        let cap = Limits { rows: None, bytes: 8 * 1024 * 1024, time: None };
        let text = "SELECT a.n, REPEAT('x', 1000) FROM lab.numbers a JOIN lab.numbers b";
        let start = Instant::now();
        let ran = run(&mut *session, text, cap);
        assert_eq!(ran.ends(), [StopReason::MemoryLimit], "{server}");
        assert_eq!(ran.result.as_ref().unwrap().stopped, StopReason::MemoryLimit);
        let memory: usize = ran.batches().map(RowBatch::memory).sum();
        assert!((8 << 20..24 << 20).contains(&memory), "{memory}");
        assert_eq!(value(&mut *session, "SELECT 1"), "1");
        assert!(start.elapsed() < Duration::from_secs(5), "{server} {:?}", start.elapsed());
    }
}

#[test]
fn a_time_limit_stops_a_statement() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let hurry = Limits { time: Some(Duration::from_millis(200)), ..EVERYTHING };
    let ran = run(&mut *session, "SELECT SLEEP(60)", hurry);
    assert_eq!(ran.error().kind, ErrorKind::TimedOut);
    // The timer of a run that has ended stops nothing.
    assert!(run(&mut *session, "SELECT 1", hurry).result.is_ok());
    assert!(run(&mut *session, "SELECT SLEEP(0.4)", EVERYTHING).result.is_ok());
}

#[test]
fn a_reader_that_goes_away_stops_the_statement() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let (sender, receiver) = async_channel::bounded(1);
    drop(receiver);
    let text = "SELECT a.n FROM lab.numbers a JOIN lab.numbers b";
    let start = Instant::now();
    let result = block_on(session.run(statement(1, text), EVERYTHING, sender));
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(value(&mut *session, "SELECT 1"), "1");
}

#[test]
fn a_slow_reader_slows_the_server_and_can_be_cancelled() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let (sender, receiver) = async_channel::bounded(2);
    let canceller = session.canceller();
    let text = "SELECT a.n FROM lab.numbers a JOIN lab.numbers b";
    let running = spawn(async move {
        let result = session.run(statement(1, text), EVERYTHING, sender).await;
        (session, result)
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(receiver.len(), 2, "no more than fits");
    // Nobody reads, and still it ends.
    block_on(canceller.cancel(RunId(1))).unwrap();
    let (mut session, result) = block_on(running).unwrap();
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert_eq!(value(&mut *session, "SELECT 1"), "1");
}

#[test]
fn rows_of_a_slow_statement_arrive_early() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let (sender, receiver) = async_channel::bounded(100);
    let text =
        "SELECT /*+ NO_BNL() */ n, REPEAT('x', 20000), SLEEP(0.02) FROM lab.numbers LIMIT 60";
    let start = Instant::now();
    let running = spawn(async move { session.run(statement(1, text), EVERYTHING, sender).await });
    let first = block_on(async {
        loop {
            if let ResultPart::Rows(rows) = receiver.recv().await.unwrap() {
                return rows.len();
            }
        }
    });
    let taken = start.elapsed();
    assert!(first < 60 && taken < Duration::from_millis(900), "{first} rows after {taken:?}");
    while block_on(receiver.recv()).is_ok() {}
    block_on(running).unwrap().unwrap();
}

#[test]
fn warnings_counts_and_several_results() {
    let mut session = connect("MYSQL84", &login(lab::ROOT)).unwrap();
    let ran = run(&mut *session, "SELECT CAST('x' AS SIGNED), 1/0", rows(500));
    let warnings = ran.result.unwrap().warnings;
    assert_eq!(warnings.len(), 2);
    assert_eq!(warnings[0].code, "1292");
    assert!(warnings[0].message.contains("INTEGER"), "{}", warnings[0].message);
    let own = "lab_running";
    for text in [
        format!("DROP DATABASE IF EXISTS {own}"),
        format!("CREATE DATABASE {own}"),
        format!("CREATE TABLE {own}.t (a INT)"),
        format!(
            "CREATE PROCEDURE {own}.p() BEGIN SELECT 1 AS a UNION SELECT 2; SELECT 'x' AS b; \
             INSERT INTO {own}.t VALUES (1), (2), (3); END"
        ),
    ] {
        run(&mut *session, &text, rows(500)).result.unwrap();
    }
    let ran = run(&mut *session, &format!("CALL {own}.p()"), rows(500));
    let names: Vec<_> = ran
        .parts
        .iter()
        .filter_map(|part| match part {
            ResultPart::Columns(columns) => Some(columns[0].name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!((names, ran.rows()), (vec!["a".into(), "b".into()], 3));
    assert_eq!(ran.ends(), [StopReason::Complete; 2]);
    assert_eq!(ran.result.unwrap().affected_rows, 3);
    let ran = run(&mut *session, &format!("UPDATE {own}.t SET a = 9"), rows(500));
    assert_eq!(ran.result.as_ref().unwrap().affected_rows, 3);
    assert!(ran.parts.is_empty(), "no result for a write");
    run(&mut *session, &format!("DROP DATABASE {own}"), rows(500)).result.unwrap();
}

#[test]
fn a_syntax_error_says_where() {
    for server in VERSIONS {
        let mut session = connect(server, &spec()).unwrap();
        for (text, at) in [
            ("SELECT 1 FORM t WHERE", "t WHERE"),
            ("SELECT 1,\n  2 + + FROM t\nWHERE x", "FROM"),
            ("SELECT 'é', 1 1", "1"),
        ] {
            let ran = run(&mut *session, text, rows(500));
            let expected = if at == "1" { text.len() - 1 } else { text.find(at).unwrap() };
            assert_eq!(ran.error().position, Some(expected), "{server}: {}", ran.error());
        }
        let ran = run(&mut *session, "SELECT * FROM", rows(500));
        assert_eq!(ran.error().position, Some(13), "{server}: {}", ran.error());
    }
}

#[test]
fn a_transaction_is_known_also_after_an_error() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    assert!(!session.in_transaction());
    run(&mut *session, "START TRANSACTION", rows(500)).result.unwrap();
    assert!(session.in_transaction());
    assert!(run(&mut *session, "SELECT nothing", rows(500)).result.is_err());
    assert!(session.in_transaction(), "an error does not end it");
    let cancel = cancel_later(session.canceller(), 1, Duration::from_millis(50));
    assert!(run(&mut *session, "SELECT SLEEP(9)", rows(500)).result.is_err());
    block_on(cancel).unwrap().0.unwrap();
    assert!(session.in_transaction(), "nor does a cancel");
    run(&mut *session, "COMMIT", rows(500)).result.unwrap();
    assert!(!session.in_transaction());
    run(&mut *session, "SET autocommit = 0", rows(500)).result.unwrap();
    run(&mut *session, "SELECT * FROM shop.products", rows(500)).result.unwrap();
    assert!(session.in_transaction());
}

/// Ends a session from outside while it runs a statement.
fn dropped(text: &'static str, before: &[&str]) -> Box<dyn Session> {
    let mut session = connect("MYSQL84", &login(lab::ROOT)).unwrap();
    for text in before {
        run(&mut *session, text, rows(500)).result.unwrap();
    }
    let id = session.server().connection_id;
    let killer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        lab::run(&["mysql", "mysql84", &format!("KILL {id}")]);
    });
    let ran = run(&mut *session, text, EVERYTHING);
    killer.join().unwrap();
    assert_eq!(ran.error().kind, ErrorKind::ConnectionLost, "{}", ran.error());
    assert!(!session.in_transaction());
    // It stays lost, and nothing is run again.
    let again = run(&mut *session, "SELECT 1", rows(500));
    assert_eq!(again.error().kind, ErrorKind::ConnectionLost);
    session
}

#[test]
fn a_drop_during_a_result_runs_nothing_again() {
    dropped("SELECT a.n FROM lab.numbers a JOIN lab.numbers b", &[]);
}

#[test]
fn a_drop_during_a_transaction_runs_nothing_again() {
    let table = "lab_drops.t";
    let create = [
        "DROP DATABASE IF EXISTS lab_drops",
        "CREATE DATABASE lab_drops",
        "CREATE TABLE lab_drops.t (a INT)",
        "START TRANSACTION",
        "INSERT INTO lab_drops.t VALUES (1)",
    ];
    dropped("INSERT INTO lab_drops.t SELECT SLEEP(60)", &create);
    let mut other = connect("MYSQL84", &login(lab::ROOT)).unwrap();
    assert_eq!(value(&mut *other, &format!("SELECT COUNT(*) FROM {table}")), "0");
    run(&mut *other, "DROP DATABASE lab_drops", rows(500)).result.unwrap();
}

#[test]
fn a_drop_during_a_cancel_ends_both() {
    let mut session = connect("MYSQL84", &login(lab::ROOT)).unwrap();
    let id = session.server().connection_id;
    let cancel = cancel_later(session.canceller(), 1, Duration::from_millis(200));
    let killer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        lab::run(&["mysql", "mysql84", &format!("KILL {id}")]);
    });
    let ran = run(&mut *session, "SELECT SLEEP(60)", rows(500));
    assert!(ran.result.is_err());
    // It may find nobody to stop any more. What counts is that it returns.
    let (_, taken) = block_on(cancel).unwrap();
    assert!(taken < Duration::from_secs(6));
    killer.join().unwrap();
}

#[test]
fn work_that_is_stopped_halfway_closes_the_connection() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let half = async {
        let work = run_async(&mut *session, statement(1, "SELECT SLEEP(60)"), rows(500));
        raptor_db::timeout(Duration::from_millis(100), work).await.is_none()
    };
    assert!(block_on(half));
    let ran = run(&mut *session, "SELECT 1", rows(500));
    assert_eq!(ran.error().kind, ErrorKind::ConnectionLost);
}

#[test]
fn an_unreachable_server_leaves_the_run_alone() {
    // The way for the `KILL` is closed while the statement goes on.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = lab::port("MYSQL84");
    std::thread::spawn(move || {
        // One connection only.
        let (mut client, _) = listener.accept().unwrap();
        drop(listener);
        let mut server = std::net::TcpStream::connect(("127.0.0.1", server)).unwrap();
        let (mut from, mut to) = (client.try_clone().unwrap(), server.try_clone().unwrap());
        std::thread::spawn(move || std::io::copy(&mut from, &mut to));
        let _ = std::io::copy(&mut server, &mut client);
    });
    let target = HostPort { host: "127.0.0.1".into(), port };
    let route = block_on(Direct.open(&target)).unwrap();
    let mut session = block_on(MySqlEngine::default().connect(&spec(), route)).unwrap();
    let cancel = cancel_later(session.canceller(), 1, Duration::from_millis(50));
    let ran = run(&mut *session, "SELECT SLEEP(0.5)", rows(500));
    assert_eq!(ran.rows(), 1);
    assert!(block_on(cancel).unwrap().0.is_err());
    assert_eq!(value(&mut *session, "SELECT 1"), "1");
}

#[test]
fn the_time_that_running_adds_is_small() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    run(&mut *session, "SELECT 1", rows(500));
    let mut measure = |name: &str, text: &str| {
        let mut times: Vec<_> = (0..200)
            .map(|_| {
                let start = Instant::now();
                run(&mut *session, text, rows(500)).result.unwrap();
                start.elapsed()
            })
            .collect();
        times.sort_unstable();
        println!("{name}: median {:?}, 95% {:?}, worst {:?}", times[100], times[190], times[199]);
        times[190]
    };
    // With the server and the network, so what we add is less.
    assert!(measure("SELECT 1", "SELECT 1") < Duration::from_millis(20));
    let many = measure("500 of 100,000 rows", "SELECT n, 'some text' FROM lab.numbers");
    assert!(many < Duration::from_millis(20));
}

#[test]
fn a_limit_does_not_shorten_what_is_written_elsewhere() {
    for server in VERSIONS {
        let mut session = connect(server, &login(lab::ROOT)).unwrap();
        run(&mut *session, "SELECT 1", rows(5)).result.unwrap();
        // The same rule, without a file to clean up.
        let mut lifted = statement(1, "SELECT @@SESSION.sql_select_limit > 1000000");
        lifted.row_limit = RowLimitUse::Lift;
        let ran = block_on(run_async(&mut *session, lifted, rows(5)));
        assert_eq!(ran.batches().next().unwrap().value(0, 0), Some(&b"1"[..]), "{server}");
    }
}

#[test]
fn the_context_of_a_session_is_known() {
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let modes = "SET sql_mode = 'ANSI_QUOTES,NO_BACKSLASH_ESCAPES'";
    run(&mut *session, modes, rows(5)).result.unwrap();
    block_on(session.use_schema("billing")).unwrap();
    let context = block_on(session.context()).unwrap();
    assert_eq!(context.current_schema.as_deref(), Some("billing"));
    assert!(context.settings.has_mode("ANSI_QUOTES"));
    assert!(context.settings.has_mode("NO_BACKSLASH_ESCAPES"));
    assert_eq!(session.server().settings, context.settings);
    let error = block_on(session.use_schema("a`b")).unwrap_err();
    assert!(error.message.contains("a`b") || error.code.is_some(), "{error}");
}
