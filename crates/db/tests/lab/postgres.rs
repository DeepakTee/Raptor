//! PostgreSQL, from the oldest supported version to the newest.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use raptor_catalog::{CatalogSnapshot, ObjectKind, ObjectName, ServerVersion};
use raptor_db::{
    ConnectSpec, DbError, Engine, ErrorKind, HostPort, IntrospectScope, IntrospectStep, Limits,
    ResultPart, Route, RowBatch, RowLimitUse, RunId, RunSummary, Session, Stage, Statement,
    StopReason, TlsMode, TlsSettings, ValueKind, block_on, postgres::PostgresEngine, sleep, spawn,
};

use crate::lab;

pub const VERSIONS: [&str; 4] = ["PG90", "PG96", "PG14", "PG18"];

pub fn spec(server: &str) -> ConnectSpec {
    let tls = if server == "PG90" {
        TlsSettings { mode: TlsMode::Off, ca_file: None }
    } else {
        TlsSettings { mode: TlsMode::Verify, ca_file: Some(lab::authority()) }
    };
    ConnectSpec {
        user: lab::APP.0.into(),
        password: Some(lab::APP.1.into()),
        database: Some("lab".into()),
        default_schema: Some("shop".into()),
        tls,
        read_only: false,
        time_zone: Some("UTC".into()),
        timeout: Duration::from_secs(10),
    }
}

fn route(server: &str) -> Route {
    Route::direct(&HostPort { host: "127.0.0.1".into(), port: lab::port(server) })
}

fn try_connect(server: &str, spec: &ConnectSpec) -> Result<Box<dyn Session>, DbError> {
    block_on(PostgresEngine::default().connect(spec, route(server)))
}

pub fn connect(server: &str) -> Box<dyn Session> {
    try_connect(server, &spec(server)).unwrap_or_else(|e| panic!("{server}: {e}"))
}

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

    fn first(&self) -> Vec<Option<String>> {
        let batch = self.batches().next().expect("it has rows");
        let ResultPart::Columns(columns) = &self.parts[0] else { panic!("columns come first") };
        let text = |at| batch.value(0, at).map(|v| String::from_utf8_lossy(v).into_owned());
        (0..columns.len()).map(text).collect()
    }

    fn end(&self) -> Option<StopReason> {
        self.parts.iter().find_map(|part| match part {
            ResultPart::End(why) => Some(*why),
            _ => None,
        })
    }

    fn ok(&self) -> &RunSummary {
        self.result.as_ref().unwrap()
    }

    fn error(&self) -> &DbError {
        self.result.as_ref().unwrap_err()
    }
}

const EVERYTHING: Limits = Limits { rows: None, bytes: u64::MAX, time: None };

fn run_with(session: &mut dyn Session, run: u64, text: &str, limits: Limits) -> Ran {
    let (sender, receiver) = async_channel::bounded(4);
    let row_limit = RowLimitUse::Cut;
    let statement = Statement { run: RunId(run), text: text.into(), row_limit, counted: false };
    block_on(async {
        let reading = spawn(async move {
            let mut parts = Vec::new();
            while let Ok(part) = receiver.recv().await {
                parts.push(part);
            }
            parts
        });
        let result = session.run(statement, limits, sender).await;
        Ran { parts: reading.await.unwrap(), result }
    })
}

fn run(session: &mut dyn Session, text: &str) -> Ran {
    // Like the app, never the same number twice: a late cancel must find nothing.
    static LAST: AtomicU64 = AtomicU64::new(1000);
    run_with(session, LAST.fetch_add(1, Ordering::Relaxed), text, EVERYTHING)
}

#[test]
fn every_version_connects_and_says_what_it_is() {
    let versions = [(9, 0), (9, 6), (14, 0), (18, 0)];
    for (server, (major, minor)) in VERSIONS.into_iter().zip(versions) {
        let mut session = connect(server);
        let info = session.server().clone();
        assert_eq!(info.settings.version.major, major, "{server}");
        assert!(info.settings.version >= ServerVersion::new(major, minor, 0));
        assert_eq!(info.encrypted, server != "PG90", "{server}");
        // 9.0 still reads `\` as an escape.
        assert_eq!(info.settings.has_mode("BACKSLASH_ESCAPES"), major == 9 && minor == 0);
        block_on(session.ping()).unwrap();
        let context = block_on(session.context()).unwrap();
        assert_eq!(context.current_schema.as_deref(), Some("shop"));
        block_on(session.close());
    }
}

#[test]
fn encryption_is_never_given_up_silently() {
    let verify = TlsSettings { mode: TlsMode::Verify, ca_file: Some(lab::authority()) };
    let tls = |server: &str, tls| try_connect(server, &ConnectSpec { tls, ..spec(server) });
    let refused = |result: Result<_, DbError>| result.map(drop).unwrap_err().kind;
    assert_eq!(refused(tls("PG90", verify.clone())), ErrorKind::TlsRefused, "it has none");
    let unknown = TlsSettings { mode: TlsMode::Verify, ca_file: None };
    assert_eq!(refused(tls("PG18", unknown)), ErrorKind::TlsRefused, "unknown authority");
    let unverified = TlsSettings { mode: TlsMode::RequireUnverified, ca_file: None };
    assert!(tls("PG18", unverified).unwrap().server().encrypted);
    // Through a tunnel, the name of the real server counts.
    let target = HostPort { host: "somewhere-else.example".into(), port: 5432 };
    let route = Route::tunnel(lab::port("PG18"), &target, Arc::new(()));
    let spec = ConnectSpec { tls: verify, ..spec("PG18") };
    let result = block_on(PostgresEngine::default().connect(&spec, route));
    assert_eq!(refused(result), ErrorKind::TlsRefused, "another host");
}

#[test]
fn failed_logins_say_which_step_failed() {
    for server in VERSIONS {
        let wrong = ConnectSpec { password: Some("wrong".into()), ..spec(server) };
        let error = try_connect(server, &wrong).map(drop).unwrap_err();
        assert_eq!((error.stage, error.code.as_deref()), (Stage::DatabaseLogin, Some("28P01")));
        let missing = ConnectSpec { default_schema: Some("nowhere".into()), ..spec(server) };
        let error = try_connect(server, &missing).map(drop).unwrap_err();
        assert_eq!(error.stage, Stage::DatabaseLogin, "{server}: {error}");
        let missing = ConnectSpec { database: Some("nowhere".into()), ..spec(server) };
        assert_eq!(
            try_connect(server, &missing).map(drop).unwrap_err().stage,
            Stage::DatabaseLogin
        );
    }
}

#[test]
fn values_arrive_exactly() {
    for server in VERSIONS {
        let mut session = connect(server);
        let ran = run(
            &mut *session,
            "SELECT 12345678901234567890123456789012345.123456789012345678901234567890::numeric,
               9223372036854775807::int8, 0.1::float8, decode('00ff10', 'hex'), NULL::text, ''::text,
               'ü😀'::text, DATE '2026-02-28', true, 'paid'::shop.order_status, ARRAY[1,2]",
        );
        let expected = [
            Some("12345678901234567890123456789012345.123456789012345678901234567890"),
            Some("9223372036854775807"),
        ];
        let row = ran.first();
        assert_eq!(row[..2], expected.map(|v| v.map(str::to_owned)), "{server}");
        assert_eq!(row[2].as_deref().unwrap().parse::<f64>().unwrap(), 0.1, "{server}");
        let batch = ran.batches().next().unwrap();
        assert_eq!(batch.value(0, 3), Some(&[0, 255, 16][..]), "{server}: bytes, not digits");
        assert_eq!(row[4], None);
        let rest: Vec<_> = row[5..].iter().flatten().map(String::as_str).collect();
        assert_eq!(rest, ["", "ü😀", "2026-02-28", "t", "paid", "{1,2}"], "{server}");
        let ResultPart::Columns(columns) = &ran.parts[0] else { panic!() };
        assert_eq!(columns[0].kind, ValueKind::Decimal);
        assert_eq!(columns[1].kind, ValueKind::Integer);
        assert!(columns[9].type_name.ends_with("order_status"), "{server}");
        assert_eq!(columns[10].type_name, "integer[]", "{server}");
    }
}

#[test]
fn a_row_limit_leaves_an_open_transaction_alone() {
    for server in VERSIONS {
        let mut session = connect(server);
        run(&mut *session, "BEGIN").ok();
        assert!(session.in_transaction());
        let changed = run(&mut *session, "UPDATE customers SET email = 'x' WHERE id = 1");
        assert_eq!(changed.ok().affected_rows, 1, "{server}");
        for limit in [1, 500, 5000] {
            let limits = Limits { rows: Some(limit), ..EVERYTHING };
            let ran = run_with(&mut *session, 2, "SELECT n FROM numbers", limits);
            assert_eq!((ran.rows() as u64, ran.end()), (limit, Some(StopReason::RowLimit)));
            assert!(ran.ok().in_transaction, "{server}");
        }
        let limits = Limits { bytes: 100_000, ..EVERYTHING };
        let ran = run_with(&mut *session, 3, "SELECT n FROM numbers", limits);
        assert_eq!(ran.end(), Some(StopReason::MemoryLimit), "{server}");
        // A cancel would have made this fail.
        let kept = run(&mut *session, "SELECT email FROM customers WHERE id = 1");
        assert_eq!(kept.first(), [Some("x".to_owned())], "{server}");
        run(&mut *session, "ROLLBACK").ok();
        assert!(!session.in_transaction());
    }
}

#[test]
fn everything_arrives_without_a_limit_and_exactly_at_it() {
    for server in VERSIONS {
        let mut session = connect(server);
        let ran = run(&mut *session, "SELECT n FROM numbers");
        assert_eq!((ran.rows(), ran.end()), (100_000, Some(StopReason::Complete)), "{server}");
        let limits = Limits { rows: Some(3), ..EVERYTHING };
        let ran = run_with(&mut *session, 2, "SELECT * FROM customers", limits);
        assert_eq!((ran.rows(), ran.end()), (3, Some(StopReason::Complete)), "{server}");
    }
}

#[test]
fn a_cancel_stops_its_run_and_no_later_one() {
    for server in VERSIONS {
        let mut session = connect(server);
        for round in 0..5 {
            let canceller = session.canceller();
            let cancelling = spawn(async move {
                sleep(Duration::from_millis(100)).await;
                canceller.cancel(RunId(round)).await
            });
            let ran = run_with(&mut *session, round, "SELECT pg_sleep(30)", EVERYTHING);
            assert_eq!(ran.error().kind, ErrorKind::Cancelled, "{server}");
            block_on(cancelling).unwrap().unwrap();
            assert_eq!(run(&mut *session, "SELECT 1").rows(), 1, "{server}: the next one runs");
        }
        let limits = Limits { time: Some(Duration::from_millis(100)), ..EVERYTHING };
        let ran = run_with(&mut *session, 9, "SELECT pg_sleep(30)", limits);
        assert_eq!(ran.error().kind, ErrorKind::TimedOut, "{server}");
    }
}

#[test]
fn errors_name_their_place_and_leave_the_session_usable() {
    for server in VERSIONS {
        let mut session = connect(server);
        let ran = run(&mut *session, "SELECT 'ü', nme FROM customers");
        assert_eq!(ran.error().code.as_deref(), Some("42703"), "{server}");
        assert_eq!(ran.error().position, Some("SELECT 'ü', ".len()), "{server}");
        for text in ["COPY customers FROM STDIN", "COPY customers TO STDOUT", "SELECT 1; SELECT 2"]
        {
            assert!(run(&mut *session, text).result.is_err(), "{server}: {text}");
            assert_eq!(run(&mut *session, "SELECT 1").rows(), 1, "{server}: after {text}");
        }
        run(&mut *session, "BEGIN").ok();
        run(&mut *session, "SELECT 1/0").error();
        assert!(session.in_transaction(), "a failed transaction is still open");
        block_on(session.context()).unwrap();
        run(&mut *session, "ROLLBACK").ok();
        let ran = run(&mut *session, "DROP TABLE IF EXISTS nothing_here");
        assert_eq!(ran.ok().warnings.len(), 1, "{server}");
        // Not possible inside a transaction, so it must not run in one.
        run(&mut *session, "VACUUM customers").ok();
    }
}

#[test]
fn a_read_only_session_refuses_changes() {
    for server in VERSIONS {
        let spec = ConnectSpec { read_only: true, ..spec(server) };
        let mut session = try_connect(server, &spec).unwrap();
        let ran = run(&mut *session, "DELETE FROM customers");
        assert_eq!(ran.error().code.as_deref(), Some("25006"), "{server}");
    }
}

fn load(session: &mut dyn Session) -> CatalogSnapshot {
    let all = IntrospectScope::AllSchemas;
    let names = block_on(session.introspect(IntrospectStep::Names, all.clone())).unwrap();
    let structure = block_on(session.introspect(IntrospectStep::Structure, all)).unwrap();
    CatalogSnapshot::default().apply(names).apply(structure)
}

#[test]
fn the_schema_is_read_on_every_version() {
    for server in VERSIONS {
        let mut session = connect(server);
        let catalog = load(&mut *session);
        let shop = catalog.schema("shop").unwrap();
        let orders = shop.relation("orders").unwrap().def();
        let columns: Vec<_> = orders.columns.iter().map(|c| (&*c.name, &*c.type_name)).collect();
        assert_eq!(columns[0], ("id", "bigint"), "{server}");
        assert_eq!(columns[3], ("total", "numeric(10,2)"), "{server}");
        assert_eq!(orders.columns[2].allowed_values, ["new", "paid", "sent"], "{server}");
        assert!(!orders.columns[1].nullable && orders.columns[3].nullable);
        let index = |name: &str| orders.indexes.iter().find(|i| i.name == name).unwrap();
        assert!(index("orders_pkey").primary && index("orders_pkey").unique);
        assert_eq!(index("by_status").columns, ["status", "created_at"], "{server}");
        assert_eq!(index("by_day").columns, [""; 0], "{server}: an expression");
        let key = &orders.foreign_keys[0];
        assert_eq!((&*key.referenced_schema, &*key.referenced_table), ("shop", "customers"));
        assert_eq!(
            (&key.columns[..], &key.referenced_columns[..]),
            (&["customer_id".to_owned()][..], &["id".to_owned()][..])
        );
        let customers = shop.relation("customers").unwrap();
        assert_eq!(customers.comment(), "People who buy");
        assert_eq!(customers.referenced_by().count(), 1);
        assert_eq!(shop.relation("paid_orders").unwrap().kind(), ObjectKind::View);
        assert!(shop.relation("group").unwrap().column("Mixed Case").is_some());

        let labels: Vec<_> = shop.objects().filter(|o| o.name() == "label").collect();
        assert_eq!(labels.len(), 2, "{server}: both overloads");
        let modes = |o: &raptor_catalog::ObjectView<'_>| o.parameters().count();
        assert_eq!(labels.iter().map(modes).collect::<Vec<_>>(), [1, 3], "{server}");
        let triggers = shop.objects().filter(|o| o.kind() == ObjectKind::Trigger);
        let runs: Vec<_> = triggers
            .map(|t| (t.parent().unwrap().to_owned(), t.extra().unwrap()["Runs"].clone()))
            .collect();
        let expected = [("customers", "after update"), ("orders", "before insert")];
        assert_eq!(runs, expected.map(|(a, b)| (a.to_owned(), b.to_owned())), "{server}");

        assert!(catalog.schema("pg_catalog").unwrap().relation("pg_class").is_some());
        assert!(catalog.schemas().all(|s| !s.name().starts_with("pg_toast")));
    }
}

#[test]
fn definitions_can_be_shown_and_a_tables_can_be_run() {
    for server in VERSIONS {
        let mut session = connect(server);
        let catalog = load(&mut *session);
        let shop = catalog.schema("shop").unwrap();
        for object in shop.objects() {
            let object = object.object_name();
            let scope = IntrospectScope::Object { schema: "shop".into(), object: object.clone() };
            let delta = block_on(session.introspect(IntrospectStep::Source, scope));
            let next = catalog.apply(delta.unwrap_or_else(|e| panic!("{server} {object:?}: {e}")));
            let source =
                next.schema("shop").unwrap().object(&object).unwrap().source().unwrap().to_owned();
            assert!(source.contains("CREATE"), "{server}: {source}");
            if object == ObjectName::new(ObjectKind::Table, "orders") {
                run(&mut *session, "BEGIN").ok();
                run(&mut *session, "DROP TABLE orders CASCADE").ok();
                // It belonged to the table.
                run(&mut *session, "CREATE SEQUENCE orders_id_seq").ok();
                for statement in source.split_inclusive(";\n") {
                    let ran = run(&mut *session, statement);
                    assert!(ran.result.is_ok(), "{server}: {statement}: {}", ran.error());
                }
                run(&mut *session, "ROLLBACK").ok();
            }
        }
    }
}

#[test]
fn an_offset_from_utc_means_the_same_as_on_mysql() {
    for server in VERSIONS {
        for (zone, noon) in [
            ("+01:00", "2026-01-01 13:00:00+01"),
            ("-03:30", "2026-01-01 08:30:00-03:30"),
            ("+00:00", "2026-01-01 12:00:00+00"),
            ("Asia/Kolkata", "2026-01-01 17:30:00+05:30"),
        ] {
            let spec = ConnectSpec { time_zone: Some(zone.into()), ..spec(server) };
            let mut session = try_connect(server, &spec).unwrap();
            let ran = run(&mut *session, "SELECT timestamptz '2026-01-01 12:00:00+00'");
            assert_eq!(ran.first(), [Some(noon.to_owned())], "{server} {zone}");
        }
    }
}

#[test]
fn a_zero_byte_fails_and_keeps_the_transaction() {
    let mut session = connect("PG18");
    run(&mut *session, "BEGIN").ok();
    run(&mut *session, "CREATE TEMPORARY TABLE kept (a int)").ok();
    let ran = run(&mut *session, "SELECT 'a\0b'");
    assert_eq!(ran.error().kind, ErrorKind::Other);
    assert_eq!(ran.error().position, Some(9));
    let error = block_on(session.use_schema("a\0b")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Other);
    assert!(session.in_transaction());
    assert_eq!(run(&mut *session, "SELECT count(*) FROM kept").first(), [Some("0".to_owned())]);
}
