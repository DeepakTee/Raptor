//! Connecting, loading and refreshing, with an engine that exists only here.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, atomic::AtomicUsize, atomic::Ordering},
    time::Duration,
};

use async_trait::async_trait;
use raptor_app::{
    catalog::{
        CatalogDelta, ColumnDef, ObjectDef, ObjectKind, SchemaChange, SchemaDef, SchemaNames,
        ServerSettings,
    },
    *,
};
use raptor_db::{
    Canceller, ConnectSpec, Engine, Explains, ResultPart, ResultSink, Route, RowBatch, ServerInfo,
    Session, Statement, secrecy::ExposeSecret,
};
use raptor_sql::mysql::MySql;
use raptor_store::{MemorySecrets, SecretError, SecretStore};

/// A server in memory. Tests change it while the app is connected.
#[derive(Default)]
struct Server {
    password: String,
    /// Tables and their columns, by schema.
    schemas: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    /// Schemas that cannot be read.
    broken: Vec<String>,
    /// Every connection is lost.
    down: bool,
    /// Panics while reading a schema.
    panics: bool,
    /// Structure waits for this.
    gate: Option<async_channel::Receiver<()>>,
    /// What was asked for, in order.
    log: Vec<String>,
    open: Arc<AtomicUsize>,
}

#[derive(Clone, Default)]
struct FakeEngine(Arc<Mutex<Server>>);

struct FakeSession {
    server: Arc<Mutex<Server>>,
    info: ServerInfo,
    open: Arc<AtomicUsize>,
}

impl Drop for FakeSession {
    fn drop(&mut self) {
        self.open.fetch_sub(1, Ordering::SeqCst);
    }
}

fn lost() -> DbError {
    DbError::new(Stage::Statement, "MARKER lost").with_kind(ErrorKind::ConnectionLost)
}

#[async_trait]
impl Engine for FakeEngine {
    fn capabilities(&self) -> &Capabilities {
        static NONE: std::sync::LazyLock<Capabilities> =
            std::sync::LazyLock::new(|| Capabilities {
                display_name: "Fake".into(),
                default_port: 1,
                databases: false,
                schemas: true,
                foreign_keys: false,
                routines: false,
                triggers: false,
                transactions: false,
                explain: Explains::Nothing,
                guards_every_plan: false,
            });
        &NONE
    }

    async fn connect(&self, spec: &ConnectSpec, _: Route) -> Result<Box<dyn Session>, DbError> {
        let mut server = self.0.lock().unwrap();
        server.log.push("connect".into());
        if server.down {
            return Err(DbError::new(Stage::DatabaseReach, "MARKER down"));
        }
        let password = spec.password.as_ref().map_or("", |p| p.expose_secret());
        if password != server.password {
            return Err(DbError::new(Stage::DatabaseLogin, "MARKER denied"));
        }
        server.open.fetch_add(1, Ordering::SeqCst);
        let info = ServerInfo { version_text: "1.0-fake".into(), ..ServerInfo::default() };
        Ok(Box::new(FakeSession { server: self.0.clone(), info, open: server.open.clone() }))
    }
}

struct NoCanceller;

#[async_trait]
impl Canceller for NoCanceller {
    async fn cancel(&self, _: raptor_db::RunId) -> Result<(), DbError> {
        Ok(())
    }
}

#[async_trait]
impl Session for FakeSession {
    fn server(&self) -> &ServerInfo {
        &self.info
    }

    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(NoCanceller)
    }

    async fn run(
        &mut self,
        statement: Statement,
        _: Limits,
        out: ResultSink,
    ) -> Result<RunSummary, DbError> {
        let mut rows = RowBatch::new(1);
        rows.push([Some(statement.text.as_bytes())]);
        let _ = out.send(ResultPart::Columns(vec![ColumnMeta::default()])).await;
        let _ = out.send(ResultPart::Rows(rows)).await;
        Ok(RunSummary::default())
    }

    async fn introspect(
        &mut self,
        step: IntrospectStep,
        scope: IntrospectScope,
    ) -> Result<CatalogDelta, DbError> {
        let gate = {
            let mut server = self.server.lock().unwrap();
            if server.down {
                return Err(lost());
            }
            server.log.push(match &scope {
                IntrospectScope::Schema(name) => name.clone(),
                _ => "names".into(),
            });
            assert!(!server.panics, "MARKER");
            server.gate.clone()
        };
        if let (Some(gate), IntrospectScope::Schema(_)) = (gate, &scope) {
            let _ = gate.recv().await;
        }
        let server = self.server.lock().unwrap();
        let table = |(name, columns): (&String, &Vec<String>)| ObjectDef {
            columns: columns
                .iter()
                .map(|name| ColumnDef { name: name.clone(), ..ColumnDef::default() })
                .collect(),
            ..ObjectDef::new(ObjectKind::Table, name.clone())
        };
        let change = match (step, scope) {
            (IntrospectStep::Structure, IntrospectScope::Schema(name)) => {
                if server.broken.contains(&name) {
                    return Err(DbError::new(Stage::Statement, "MARKER broken"));
                }
                let objects = server.schemas.get(&name).into_iter().flatten().map(table).collect();
                SchemaChange::Structure(SchemaDef { name, objects, ..SchemaDef::default() })
            }
            _ => SchemaChange::Names(
                server
                    .schemas
                    .iter()
                    .map(|(name, tables)| SchemaNames {
                        name: name.clone(),
                        objects: tables.iter().map(|t| table(t).object_name()).collect(),
                    })
                    .collect(),
            ),
        };
        Ok(CatalogDelta { settings: Some(ServerSettings::default()), changes: vec![change] })
    }

    async fn ping(&mut self) -> Result<(), DbError> {
        if self.server.lock().unwrap().down { Err(lost()) } else { Ok(()) }
    }

    async fn close(self: Box<Self>) {}
}

struct App {
    service: LocalService,
    events: EventStream,
    engine: FakeEngine,
    profile: Profile,
    folder: tempfile::TempDir,
}

/// A Keychain that the user has not unlocked.
struct Locked;

impl SecretStore for Locked {
    fn get(
        &self,
        _: &str,
        _: SecretKind,
    ) -> Result<Option<raptor_db::secrecy::SecretString>, SecretError> {
        Err(SecretError::Unavailable)
    }

    fn set(
        &self,
        _: &str,
        _: SecretKind,
        _: &raptor_db::secrecy::SecretString,
    ) -> Result<(), SecretError> {
        Err(SecretError::Unavailable)
    }

    fn delete(&self, _: &str, _: SecretKind) -> Result<(), SecretError> {
        Ok(())
    }
}

fn service(
    engine: &FakeEngine,
    folder: &tempfile::TempDir,
    secrets: Arc<dyn SecretStore>,
    timing: Timing,
) -> LocalService {
    service_reading(engine, folder, secrets, timing, |settings| Arc::new(MySql::new(settings)))
}

/// The same for a server with another language.
fn service_reading(
    engine: &FakeEngine,
    folder: &tempfile::TempDir,
    secrets: Arc<dyn SecretStore>,
    timing: Timing,
    language: fn(&ServerSettings) -> Arc<dyn raptor_sql::Language>,
) -> LocalService {
    let kind = EngineKind { engine: Arc::new(engine.clone()), dialect: Arc::new(language) };
    LocalService::new(Setup {
        engines: vec![("fake".into(), kind)],
        folders: Some(Folders::inside(folder.path()).unwrap()),
        secrets,
        timing,
        ..Setup::default()
    })
}

fn table(columns: &[&str]) -> Vec<String> {
    columns.iter().map(|c| (*c).to_owned()).collect()
}

fn app_with(timing: Timing, secrets: Arc<dyn SecretStore>) -> App {
    let engine = FakeEngine::default();
    {
        let mut server = engine.0.lock().unwrap();
        for (schema, name, columns) in [
            ("a_first", "t", &["id"][..]),
            ("billing", "invoices", &["id", "order_id"]),
            ("shop", "orders", &["id", "total"]),
        ] {
            let tables = server.schemas.entry(schema.into()).or_default();
            tables.insert(name.into(), table(columns));
        }
    }
    let folder = tempfile::tempdir().unwrap();
    let service = service(&engine, &folder, secrets, timing);
    let mut profile = Profile::new("Test", "fake", "db.example.com", 1);
    profile.default_schema = Some("shop".into());
    let events = service.events();
    App { service, events, engine, profile, folder }
}

/// An app with a saved profile and an empty password.
fn app() -> App {
    let app = app_with(Timing::default(), Arc::new(MemorySecrets::default()));
    app.save("");
    app
}

impl App {
    fn id(&self) -> ProfileId {
        ProfileId(self.profile.id.clone())
    }

    fn save(&self, password: &str) {
        let secrets = vec![(SecretKind::DatabasePassword, password.into())];
        let profile = Box::new(self.profile.clone());
        self.ok(Command::SaveProfile { profile, secrets });
    }

    fn send(&self, command: Command) -> JobId {
        self.service.submit(Request { actor: Actor::User, command, limits: Limits::default() })
    }

    fn next(&self, job: JobId) -> EventKind {
        loop {
            let next = raptor_db::block_on(raptor_db::timeout(
                Duration::from_secs(10),
                self.events.next(),
            ));
            let event = next.expect("something happens").expect("the service runs");
            if event.job == job {
                return event.kind;
            }
        }
    }

    /// Every event up to the last.
    fn all(&self, job: JobId) -> Vec<EventKind> {
        let mut found = Vec::new();
        while !matches!(found.last(), Some(EventKind::Finished { .. } | EventKind::Failed(_))) {
            found.push(self.next(job));
        }
        found
    }

    fn ok(&self, command: Command) -> Vec<EventKind> {
        let found = self.all(self.send(command));
        assert_eq!(found.last(), Some(&EventKind::Finished { summary: None }), "{found:?}");
        found
    }

    fn fails(&self, command: Command) -> ServiceError {
        match self.all(self.send(command)).pop() {
            Some(EventKind::Failed(error)) => error,
            other => panic!("{other:?}"),
        }
    }

    fn connect(&self) -> Vec<EventKind> {
        self.ok(Command::Connect { profile: self.id() })
    }

    fn refresh(&self, scope: IntrospectScope) -> Command {
        Command::Refresh { profile: self.id(), step: IntrospectStep::Structure, scope }
    }

    fn server<T>(&self, change: impl FnOnce(&mut Server) -> T) -> T {
        change(&mut self.engine.0.lock().unwrap())
    }

    fn take_log(&self) -> Vec<String> {
        self.server(|s| std::mem::take(&mut s.log))
    }

    fn sessions(&self) -> usize {
        self.server(|s| s.open.load(Ordering::SeqCst))
    }

    fn columns(&self, schema: &str, table: &str) -> Vec<String> {
        let catalog = self.service.catalog(&self.id()).unwrap();
        let Some(schema) = catalog.schema(schema) else { return Vec::new() };
        let found = schema.relation(table).map(|t| t.def().columns);
        found.unwrap_or_default().into_iter().map(|c| c.name).collect()
    }

    fn labels(&self, sql: &str) -> Vec<String> {
        let (before, after) = sql.split_once('|').unwrap();
        let found = self.ok(Command::Complete {
            profile: Some(self.id()),
            current_schema: Some("shop".into()),
            text: format!("{before}{after}"),
            cursor: before.len(),
            document_version: 1,
            trigger: CompletionTrigger::Invoked,
        });
        let Some(EventKind::Completed(list)) = found.first() else { panic!("{found:?}") };
        list.items.iter().map(|i| i.label.clone()).collect()
    }
}

/// Whether the last catalog of a job was marked as stale.
fn stale(events: &[EventKind]) -> bool {
    let last = events.iter().rev().find_map(|e| match e {
        EventKind::CatalogChanged { stale, .. } => Some(*stale),
        _ => None,
    });
    last.expect("the catalog changed")
}

#[test]
fn a_new_engine_needs_no_change_in_app_or_catalog() {
    let app = app();
    let events = app.connect();
    let expected = EventKind::Connected {
        profile: app.id(),
        server_version: "1.0-fake".into(),
        encrypted: false,
    };
    assert_eq!(events[0], expected);
    // Names at once, then each schema as it lands, and the time at the end.
    let changes = events.iter().filter(|e| matches!(e, EventKind::CatalogChanged { .. }));
    assert_eq!(changes.count(), 5);
    assert_eq!(app.take_log(), ["connect", "names", "shop", "a_first", "billing"]);
    assert_eq!(app.columns("billing", "invoices"), ["id", "order_id"]);
    assert_eq!(app.labels("SELECT | FROM orders")[..2], ["id", "total"]);

    // And it returns rows.
    let rows = raptor_db::block_on(async {
        let route = Route::direct(&raptor_db::HostPort { host: "h".into(), port: 1 });
        let spec = ConnectSpec {
            user: String::new(),
            password: None,
            database: None,
            default_schema: None,
            tls: Default::default(),
            read_only: false,
            time_zone: None,
            timeout: Duration::from_secs(1),
        };
        let mut session = app.engine.connect(&spec, route).await.unwrap();
        let (sender, receiver) = async_channel::unbounded();
        let statement = Statement {
            run: raptor_db::RunId(1),
            text: "hello".into(),
            row_limit: Default::default(),
            counted: false,
        };
        session.run(statement, Limits::default(), sender).await.unwrap();
        receiver.recv().await.unwrap();
        receiver.recv().await.unwrap()
    });
    let ResultPart::Rows(rows) = rows else { panic!("expected rows") };
    assert_eq!(rows.value(0, 0), Some(&b"hello"[..]));
}

#[test]
fn a_schema_that_a_tab_needs_jumps_the_queue() {
    let app = app();
    let (sender, gate) = async_channel::unbounded();
    app.server(|s| s.gate = Some(gate));
    let job = app.send(Command::Connect { profile: app.id() });
    while app.server(|s| s.log.len()) < 3 {
        std::thread::sleep(Duration::from_millis(1));
    }
    app.ok(Command::UseSchema { profile: app.id(), schema: "billing".into() });
    // Meanwhile everything that is known can be used.
    assert_eq!(app.labels("SELECT * FROM billing.|"), ["invoices"]);
    for _ in 0..3 {
        sender.try_send(()).unwrap();
    }
    app.all(job);
    assert_eq!(app.take_log()[2..], ["shop", "billing", "a_first"]);
}

#[test]
fn the_cache_is_used_before_the_server_answers_and_when_it_does_not() {
    let App { service: first, events, engine, profile, folder } = app();
    let app = App { service: first, events, engine, profile, folder };
    let before = app.connect();
    assert!(!stale(&before));
    app.ok(Command::Accept { profile: app.id(), label: "total".into() });
    app.ok(Command::Disconnect { profile: app.id() });
    assert_eq!(app.sessions(), 0);
    let App { service: old, engine, profile, folder, .. } = app;
    drop(old);

    let secrets = Arc::new(MemorySecrets::default());
    secrets.set(&profile.id, SecretKind::DatabasePassword, &"".into()).unwrap();
    let service = service(&engine, &folder, secrets, Timing::default());
    let app = App { events: service.events(), service, engine, profile, folder };
    app.server(|s| s.down = true);
    let events = app.all(app.send(Command::Connect { profile: app.id() }));
    let EventKind::CatalogChanged { stale: false, refreshed: Some(_), .. } = events[0] else {
        panic!("expected the cached schema first, not {events:?}")
    };
    assert!(stale(&events));
    let Some(EventKind::Failed(ServiceError::Database(error))) = events.last() else {
        panic!("{events:?}")
    };
    assert_eq!(error.stage, Stage::DatabaseReach);
    assert_eq!(app.labels("SELECT | FROM orders")[0], "total", "accepted last time");

    // The server is back, with a new column.
    app.server(|s| {
        s.down = false;
        s.schemas.get_mut("shop").unwrap().insert("orders".into(), table(&["id", "note"]));
    });
    assert!(!stale(&app.connect()));
    assert_eq!(app.columns("shop", "orders"), ["id", "note"]);
}

#[test]
fn a_schema_that_fails_keeps_its_old_state_and_the_others_go_on() {
    let app = app();
    app.connect();
    app.server(|s| {
        s.broken = vec!["shop".into()];
        for name in ["shop", "billing"] {
            let tables = s.schemas.get_mut(name).unwrap();
            tables.values_mut().for_each(|columns| columns.push("new".into()));
        }
    });
    let events = app.all(app.send(app.refresh(IntrospectScope::AllSchemas)));
    assert!(matches!(events.last(), Some(EventKind::Failed(ServiceError::Database(_)))));
    assert!(stale(&events));
    assert_eq!(app.columns("shop", "orders"), ["id", "total"]);
    assert_eq!(app.columns("billing", "invoices"), ["id", "order_id", "new"]);

    // Only a refresh of what failed makes it good.
    let other = app.ok(app.refresh(IntrospectScope::Schema("billing".into())));
    assert!(stale(&other));
    app.server(|s| s.broken.clear());
    let good = app.ok(app.refresh(IntrospectScope::Schema("shop".into())));
    assert!(!stale(&good));
    assert_eq!(app.columns("shop", "orders"), ["id", "total", "new"]);
}

#[test]
fn ddl_refreshes_what_it_names() {
    let app = app();
    app.connect();
    let run = |text: &str| {
        app.send(Command::Run {
            tab: TabId(1),
            profile: app.id(),
            current_schema: Some("shop".into()),
            text: text.into(),
            part: RunPart::All,
            values: Vec::new(),
            approved: Vec::new(),
        })
    };
    app.all(run("SELECT 1"));
    app.take_log();
    let ddl = |statement: &str| {
        let job = run(statement);
        // The refresh is a job of its own.
        while let Some(event) = app.events.next_blocking() {
            assert!(!matches!(event.kind, EventKind::Failed(_)), "{event:?}");
            if event.job != job && matches!(event.kind, EventKind::Finished { .. }) {
                break;
            }
        }
        app.take_log()
    };
    app.server(|s| {
        s.schemas.get_mut("shop").unwrap().get_mut("orders").unwrap().push("note".into());
    });
    assert_eq!(ddl("ALTER TABLE orders ADD note TEXT"), ["names", "shop"]);
    assert_eq!(app.columns("shop", "orders"), ["id", "total", "note"]);

    app.server(|s| {
        s.schemas.get_mut("billing").unwrap().insert("b".into(), table(&["x"]));
    });
    assert_eq!(ddl("CREATE TABLE `billing`.b (x INT)"), ["names", "shop", "billing"]);
    assert_eq!(app.columns("billing", "b"), ["x"]);

    app.server(|s| {
        s.schemas.remove("a_first");
        s.schemas.insert("fresh".into(), BTreeMap::from([("n".into(), table(&["y"]))]));
    });
    assert_eq!(ddl("DROP DATABASE a_first"), ["names", "shop", "fresh"]);
    assert!(app.service.catalog(&app.id()).unwrap().schema("a_first").is_none());
    assert_eq!(app.columns("fresh", "n"), ["y"]);
}

#[test]
fn focus_refreshes_at_most_once_in_a_while() {
    let timing = Timing { focus: Duration::from_millis(300), ..Timing::default() };
    let app = app_with(timing, Arc::new(MemorySecrets::default()));
    app.save("");
    let focus = || {
        app.ok(Command::WindowFocused { profile: app.id(), schema: "shop".into() });
        app.take_log()
    };
    assert_eq!(focus(), [""; 0], "not connected");
    app.connect();
    app.take_log();
    std::thread::sleep(Duration::from_millis(320));
    assert_eq!(focus(), ["names", "shop"]);
    assert_eq!(focus(), [""; 0]);
}

#[test]
fn an_idle_session_closes_and_comes_back() {
    let timing = Timing { minute: Duration::from_millis(2), ..Timing::default() };
    let app = app_with(timing, Arc::new(MemorySecrets::default()));
    app.save("");
    app.connect();
    while app.sessions() > 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    app.take_log();
    app.ok(app.refresh(IntrospectScope::Schema("shop".into())));
    assert_eq!(app.take_log(), ["connect", "names", "shop"]);
}

#[test]
fn the_user_is_asked_for_a_password_and_nobody_else_answers() {
    let app = app_with(Timing::default(), Arc::new(MemorySecrets::default()));
    app.ok(Command::SaveProfile { profile: Box::new(app.profile.clone()), secrets: vec![] });
    app.server(|s| s.password = "right".into());
    let connect = || {
        let job = app.send(Command::Connect { profile: app.id() });
        assert_eq!(app.next(job), EventKind::Asked(Question::Secret(SecretKind::DatabasePassword)));
        job
    };
    let answer = |job, secret: &str, remember| {
        let answer = Answer::Secret { secret: secret.into(), remember };
        app.send(Command::Answer { job, answer });
        app.all(job)
    };
    let refused = connect();
    assert_eq!(app.take_log(), [""; 0], "no login before the answer");
    app.ok(Command::Answer { job: refused, answer: Answer::Refuse });

    // A wrong answer is forgotten.
    let events = answer(connect(), "wrong", true);
    assert!(matches!(events.last(), Some(EventKind::Failed(ServiceError::Database(_)))));
    let events = answer(connect(), "right", true);
    assert!(matches!(events.last(), Some(EventKind::Finished { .. })));

    // A right one is saved.
    app.ok(Command::Disconnect { profile: app.id() });
    app.connect();
    let late = Command::Answer { job: refused, answer: Answer::Refuse };
    assert_eq!(app.fails(late), ServiceError::NotFound);
}

#[test]
fn without_a_keychain_secrets_stay_in_memory() {
    let app = app_with(Timing::default(), Arc::new(Locked));
    app.server(|s| s.password = "pw".into());
    let secrets = vec![(SecretKind::DatabasePassword, "pw".into())];
    let saved = app.ok(Command::SaveProfile { profile: Box::new(app.profile.clone()), secrets });
    assert!(saved.contains(&EventKind::SecretsNotSaved));
    app.connect();
}

#[test]
fn a_connection_can_be_cancelled_while_it_asks() {
    let app = app_with(Timing::default(), Arc::new(MemorySecrets::default()));
    app.ok(Command::SaveProfile { profile: Box::new(app.profile.clone()), secrets: vec![] });
    for disconnect in [false, true] {
        let job = app.send(Command::Connect { profile: app.id() });
        assert!(matches!(app.next(job), EventKind::Asked(_)));
        if disconnect {
            app.send(Command::Disconnect { profile: app.id() });
        } else {
            app.send(Command::Cancel { job });
        }
        assert_eq!(app.next(job), EventKind::Failed(ServiceError::Cancelled));
    }
}

#[test]
fn loading_can_be_cancelled_while_the_server_is_silent() {
    let app = app();
    let (sender, gate) = async_channel::unbounded::<()>();
    app.server(|s| s.gate = Some(gate));
    let first = app.send(Command::Connect { profile: app.id() });
    while app.server(|s| s.log.len()) < 3 {
        std::thread::sleep(Duration::from_millis(1));
    }
    let second = app.send(app.refresh(IntrospectScope::AllSchemas));
    app.send(Command::Cancel { job: first });
    assert_eq!(app.all(first).pop(), Some(EventKind::Failed(ServiceError::Cancelled)));
    // The other job goes on, on a new session.
    app.server(|s| s.gate = None);
    drop(sender);
    assert!(matches!(app.all(second).pop(), Some(EventKind::Finished { .. })));
    assert_eq!(app.columns("shop", "orders"), ["id", "total"]);
}

#[test]
fn commands_take_effect_in_the_order_they_were_sent() {
    let app = app();
    for _ in 0..50 {
        let mut profile = app.profile.clone();
        profile.id = Profile::new("", "fake", "", 1).id;
        let id = ProfileId(profile.id.clone());
        let secrets = vec![(SecretKind::DatabasePassword, "".into())];
        app.send(Command::SaveProfile { profile: Box::new(profile), secrets });
        let connect = app.send(Command::Connect { profile: id.clone() });
        app.send(Command::DeleteProfile { profile: id });
        // Deleting may cut it short, but it was there.
        let last = app.all(connect).pop();
        assert_ne!(last, Some(EventKind::Failed(ServiceError::NotFound)));
    }
}

#[test]
fn testing_a_connection_saves_nothing() {
    let app = app_with(Timing::default(), Arc::new(MemorySecrets::default()));
    app.server(|s| s.password = "pw".into());
    let test = |password: &str| Command::TestConnection {
        profile: Box::new(app.profile.clone()),
        secrets: vec![(SecretKind::DatabasePassword, password.into())],
    };
    let tested = EventKind::Tested { server_version: "1.0-fake".into(), encrypted: false };
    assert_eq!(app.ok(test("pw"))[0], tested);
    assert!(matches!(app.fails(test("no")), ServiceError::Database(_)));
    assert_eq!(app.sessions(), 0);
    assert_eq!(app.ok(Command::ListProfiles)[0], EventKind::Profiles(vec![]));
    assert_eq!(app.fails(Command::Connect { profile: app.id() }), ServiceError::NotFound);
}

#[test]
fn deleting_a_profile_leaves_nothing_behind() {
    let app = app();
    app.connect();
    app.ok(Command::Accept { profile: app.id(), label: "orders".into() });
    let events = app.ok(Command::DeleteProfile { profile: app.id() });
    assert!(events.contains(&EventKind::Profiles(vec![])));
    assert_eq!(app.sessions(), 0);
    assert!(app.service.catalog(&app.id()).is_none());
    for folder in ["cache", "data/recent"] {
        let left = std::fs::read_dir(app.folder.path().join(folder)).unwrap().count();
        assert_eq!(left, 0, "{folder}");
    }
}

#[test]
fn a_panic_while_loading_ends_the_job_and_the_next_try_works() {
    let app = app();
    app.server(|s| s.panics = true);
    let error = app.fails(Command::Connect { profile: app.id() });
    assert!(matches!(&error, ServiceError::Internal(text) if !text.contains("MARKER")));
    let app = App { engine: app.engine.clone(), ..app };
    app.engine.0.clear_poison();
    app.server(|s| s.panics = false);
    app.connect();
}

#[test]
fn dropping_the_service_closes_every_session() {
    let app = app();
    app.connect();
    assert_eq!(app.sessions(), 1);
    let App { service, events, engine, .. } = app;
    drop(service);
    while events.next_blocking().is_some() {}
    let open = engine.0.lock().unwrap().open.clone();
    assert_eq!(open.load(Ordering::SeqCst), 0);
}

#[test]
fn logs_say_what_happened_and_nothing_private() {
    let app = app();
    app.connect();
    app.server(|s| s.broken = vec!["shop".into()]);
    app.fails(app.refresh(IntrospectScope::Schema("shop".into())));
    let path = app.folder.path().join("logs/app.log");
    let read = || std::fs::read_to_string(&path).unwrap_or_default();
    while !read().contains("refresh_failed") {
        std::thread::sleep(Duration::from_millis(5));
    }
    let text = read();
    assert!(text.contains(" connected job="), "{text}");
    assert!(!text.contains("MARKER") && !text.contains("shop") && !text.contains("example"));
}

#[test]
fn a_changed_schema_is_found_however_its_name_is_written() {
    let mut app = app();
    let secrets = Arc::new(MemorySecrets::default());
    app.service = service_reading(&app.engine, &app.folder, secrets, Timing::default(), |s| {
        Arc::new(raptor_sql::postgres::Postgres::new(s))
    });
    app.events = app.service.events();
    app.save("");
    app.connect();
    for (statement, expected) in [
        ("ALTER TABLE Billing.invoices ADD COLUMN note text", vec!["names", "shop", "billing"]),
        // With quotes it is another name.
        ("ALTER TABLE \"Billing\".invoices ADD COLUMN note text", vec!["names", "shop"]),
    ] {
        app.take_log();
        let job = app.send(Command::Run {
            tab: TabId(1),
            profile: app.id(),
            current_schema: Some("shop".into()),
            text: statement.into(),
            part: RunPart::All,
            values: Vec::new(),
            approved: Vec::new(),
        });
        while let Some(event) = app.events.next_blocking() {
            if event.job != job && matches!(event.kind, EventKind::Finished { .. }) {
                break;
            }
        }
        let mut log = app.take_log();
        log.retain(|entry| entry != "connect");
        assert_eq!(log, expected, "{statement}");
    }
}
