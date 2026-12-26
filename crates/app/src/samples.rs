//! A database server that exists only in memory, for tests and pictures of
//! front ends, which may not reach the database layer themselves.

use std::{
    collections::{HashMap, VecDeque},
    future::poll_fn,
    path::Path,
    pin::pin,
    sync::{Arc, Mutex},
    task::Poll,
};

use async_trait::async_trait;
use raptor_catalog::{
    CatalogDelta, ColumnDef, ObjectDef, ObjectKind, ParameterDef, ParameterMode, SchemaChange,
    SchemaNames, test_support,
};
use raptor_db::{
    Canceller, Capabilities, ColumnMeta, ConnectSpec, ConnectionUri, DbError, Engine, ErrorKind,
    IntrospectScope, IntrospectStep, Limits, Origin, Plan, PlanGuard, ResultPart, ResultSink,
    Route, RowBatch, RowLimitUse, RunId, RunSummary, ServerInfo, Session, SessionContext,
    SourceColumn, Stage, Statement, StopReason, UriError, ValueKind, mysql::MySqlEngine,
    secrecy::ExposeSecret, ssh::SshFiles,
};
use raptor_sql::mysql::MySql;

use crate::{EngineKind, Folders, Setup, jobs::lock};

/// What the server is like. Tests change it while the app is connected.
#[derive(Default)]
pub struct SampleState {
    /// The only right password.
    pub password: String,
    /// The next logins fail with these.
    pub failures: VecDeque<DbError>,
    /// Everything it has.
    pub schemas: CatalogDelta,
    /// How often somebody has logged in.
    pub logins: usize,
    /// Logging in waits until this channel is closed.
    pub login_gate: Option<async_channel::Receiver<()>>,
    /// Reading a schema fails with this.
    pub unreadable: Option<DbError>,
    /// Reading a schema waits until this channel is closed.
    pub gate: Option<async_channel::Receiver<()>>,
    /// What statements answer, by their exact text. Others change nothing and
    /// return nothing.
    pub answers: HashMap<String, SampleAnswer>,
    /// It does not stop statements that are cancelled.
    pub stubborn: bool,
    /// The next cancels fail with these, and stop nothing.
    pub cancel_failures: VecDeque<DbError>,
    /// After an error, a transaction refuses everything until it is rolled back, as
    /// on PostgreSQL.
    pub strict: bool,
    /// Every statement that has arrived.
    pub ran: Vec<String>,
    /// The default schema of each of them.
    pub ran_in: Vec<Option<String>>,
}

/// What a statement answers.
#[derive(Clone, Default)]
pub struct SampleAnswer {
    /// The result sets.
    pub results: Vec<SampleRows>,
    /// How it ends, apart from what depends on the results.
    pub summary: RunSummary,
    /// It fails with this, after the results.
    pub error: Option<DbError>,
    /// The session has these SQL modes from now on.
    pub sql_modes: Option<Vec<String>>,
    /// It ends only when this channel is closed, or when it is cancelled.
    pub gate: Option<async_channel::Receiver<()>>,
}

/// A result set.
#[derive(Clone, Default)]
pub struct SampleRows {
    /// Its columns.
    pub columns: Vec<ColumnMeta>,
    /// The values, row by row. `None` is `NULL`.
    pub rows: Vec<Vec<Option<String>>>,
}

impl SampleRows {
    /// A result with text columns.
    pub fn new(columns: &[(&str, ValueKind)], rows: Vec<Vec<Option<String>>>) -> Self {
        let columns = columns.iter().map(|(name, kind)| ColumnMeta {
            name: (*name).into(),
            type_name: format!("{kind:?}").to_lowercase(),
            kind: *kind,
            table: Some("orders".into()),
            ..ColumnMeta::default()
        });
        Self { columns: columns.collect(), rows }
    }

    /// Says that the columns are those of a table with the same names.
    pub fn from_table(mut self, schema: &str, table: &str) -> Self {
        for column in &mut self.columns {
            let (schema, name) = (schema.to_owned(), column.name.clone());
            let source = SourceColumn { schema, table: table.into(), column: name };
            (column.table, column.origin) = (Some(table.into()), Some(Origin::Named(source)));
        }
        self
    }
}

/// A server in memory.
#[derive(Clone)]
pub struct SampleServer {
    state: Arc<Mutex<SampleState>>,
    mysql: Arc<MySqlEngine>,
}

impl Default for SampleServer {
    /// Has the schemas `shop` and `billing`, with a view, a routine and a trigger.
    fn default() -> Self {
        let mut schemas = test_support::shop_and_billing();
        if let Some(SchemaChange::Structure(shop)) = schemas.changes.first_mut() {
            let column = |name: &str, comment: &str| ColumnDef {
                name: name.into(),
                type_name: "bigint".into(),
                comment: comment.into(),
                ..ColumnDef::default()
            };
            shop.objects.push(ObjectDef {
                columns: vec![column("order_id", "The order"), column("total", "")],
                ..ObjectDef::new(ObjectKind::View, "paid_orders")
            });
            shop.objects.push(ObjectDef {
                parameters: vec![ParameterDef {
                    name: "order_id".into(),
                    type_name: "bigint".into(),
                    mode: ParameterMode::In,
                }],
                ..ObjectDef::new(ObjectKind::Procedure, "close_order")
            });
            shop.objects.push(ObjectDef {
                parent: Some("orders".into()),
                ..ObjectDef::new(ObjectKind::Trigger, "orders_log")
            });
            if let Some(customers) = shop.objects.first_mut() {
                customers.comment = "Everybody who has bought something".into();
                customers.extra.insert("Engine".into(), "InnoDB".into());
            }
        }
        let state = SampleState { schemas, ..SampleState::default() };
        Self { state: Arc::new(Mutex::new(state)), mysql: Arc::default() }
    }
}

impl SampleServer {
    /// Looks at the server or changes it.
    pub fn with<T>(&self, change: impl FnOnce(&mut SampleState) -> T) -> T {
        change(&mut lock(&self.state))
    }

    /// A service that knows only this server and keeps its files in a folder,
    /// also those that are usually in `~/.ssh`.
    pub fn setup(&self, folder: &Path) -> std::io::Result<Setup> {
        let kind = EngineKind {
            engine: Arc::new(self.clone()),
            dialect: Arc::new(|settings| Arc::new(MySql::new(settings))),
        };
        Ok(Setup {
            engines: vec![("mysql".into(), kind)],
            folders: Some(Folders::inside(folder)?),
            ssh_files: SshFiles {
                known_hosts: vec![folder.join("known_hosts")],
                config: folder.join("ssh_config"),
                agent: None,
                home: folder.into(),
            },
            ..Setup::default()
        })
    }
}

#[async_trait]
impl Engine for SampleServer {
    fn capabilities(&self) -> &Capabilities {
        self.mysql.capabilities()
    }

    fn owns_uri(&self, uri: &str) -> bool {
        self.mysql.owns_uri(uri)
    }

    fn read_uri(&self, uri: &str) -> Result<ConnectionUri, UriError> {
        self.mysql.read_uri(uri)
    }

    fn write_uri(&self, settings: &ConnectionUri) -> Option<String> {
        self.mysql.write_uri(settings)
    }

    fn explain(&self, statement: &str, measured: bool, generic: bool) -> Option<String> {
        self.mysql.explain(statement, measured, generic)
    }

    fn read_plan(&self, answer: &str) -> Option<Plan> {
        self.mysql.read_plan(answer)
    }

    async fn connect(&self, spec: &ConnectSpec, _: Route) -> Result<Box<dyn Session>, DbError> {
        let gate = self.with(|state| state.login_gate.clone());
        if let Some(gate) = gate {
            let _ = gate.recv().await;
        }
        let mut state = lock(&self.state);
        if let Some(failure) = state.failures.pop_front() {
            return Err(failure);
        }
        let password = spec.password.as_ref().map_or("", |password| password.expose_secret());
        if password != state.password {
            let message = "Access denied for this user (using password: YES)";
            let mut error = DbError::new(Stage::DatabaseLogin, message);
            error.code = Some("1045".into());
            return Err(error);
        }
        state.logins += 1;
        let settings = state.schemas.settings.clone().unwrap_or_default();
        let info = ServerInfo {
            settings,
            version_text: "8.4.0-sample".into(),
            connection_id: state.logins as u64,
            encrypted: false,
        };
        let (stop, stopped) = async_channel::bounded(1);
        Ok(Box::new(SampleSession {
            server: self.clone(),
            info,
            in_transaction: false,
            failed: false,
            schema: spec.default_schema.clone(),
            cancel: Arc::new(Cancel { server: self.clone(), running: Mutex::default(), stop }),
            stopped,
        }))
    }
}

fn in_failed_transaction() -> DbError {
    let mut error = DbError::new(Stage::Statement, "current transaction is aborted");
    error.code = Some("25P02".into());
    error
}

struct SampleSession {
    server: SampleServer,
    info: ServerInfo,
    in_transaction: bool,
    /// The open transaction refuses everything but its end.
    failed: bool,
    schema: Option<String>,
    cancel: Arc<Cancel>,
    stopped: async_channel::Receiver<()>,
}

struct Cancel {
    server: SampleServer,
    running: Mutex<Option<RunId>>,
    stop: async_channel::Sender<()>,
}

#[async_trait]
impl Canceller for Cancel {
    async fn cancel(&self, run: RunId) -> Result<(), DbError> {
        if self.server.with(|state| state.stubborn) {
            let error = DbError::new(Stage::Statement, "The statement still runs.");
            return Err(error.with_kind(ErrorKind::StillRunning));
        }
        if let Some(failure) = self.server.with(|state| state.cancel_failures.pop_front()) {
            return Err(failure);
        }
        if *lock(&self.running) == Some(run) {
            let _ = self.stop.try_send(());
        }
        Ok(())
    }
}

impl SampleSession {
    async fn answer(
        &mut self,
        statement: &Statement,
        limits: Limits,
        out: &ResultSink,
    ) -> Result<RunSummary, DbError> {
        let answer = self.server.with(|state| {
            state.ran.push(statement.text.clone());
            state.ran_in.push(self.schema.clone());
            state.answers.get(&statement.text).cloned()
        });
        let SampleAnswer { results, mut summary, error, sql_modes, gate } =
            answer.unwrap_or_default();
        if let Some(modes) = sql_modes {
            self.info.settings.sql_modes = modes;
        }
        let limit = limits.rows.filter(|_| statement.row_limit == RowLimitUse::Cut);
        for SampleRows { columns, rows } in results {
            let count = columns.len();
            let _ = out.send(ResultPart::Columns(columns)).await;
            let shown = limit.map_or(rows.len(), |limit| rows.len().min(limit as usize));
            for group in rows[..shown].chunks(1000) {
                let mut batch = RowBatch::new(count);
                for row in group {
                    batch.push(row.iter().map(|value| value.as_ref().map(|v| v.as_bytes())));
                }
                let _ = out.send(ResultPart::Rows(batch)).await;
            }
            if let Some(gate) = &gate {
                self.wait(gate).await?;
            }
            summary.stopped =
                if shown < rows.len() { StopReason::RowLimit } else { StopReason::Complete };
            let _ = out.send(ResultPart::End(summary.stopped)).await;
        }
        if let Some(gate) = &gate {
            self.wait(gate).await?;
        }
        let words = statement.text.to_uppercase();
        let first = words.split_whitespace().next();
        if self.failed && !matches!(first, Some("COMMIT" | "ROLLBACK")) {
            return Err(in_failed_transaction());
        }
        self.failed =
            self.in_transaction && error.is_some() && self.server.with(|state| state.strict);
        match first {
            Some("BEGIN" | "START") => self.in_transaction = true,
            Some("COMMIT" | "ROLLBACK") => self.in_transaction = false,
            // The default schema is gone with it.
            Some("DROP") if words.starts_with("DROP DATABASE ") => {
                let gone = statement.text.split_whitespace().nth(2);
                self.schema.take_if(|schema| Some(schema.as_str()) == gone);
            }
            Some("USE") => self.schema = statement.text.split_whitespace().nth(1).map(Into::into),
            _ => {}
        }
        summary.in_transaction = self.in_transaction;
        error.map_or(Ok(summary), Err)
    }

    async fn wait(&self, gate: &async_channel::Receiver<()>) -> Result<(), DbError> {
        let (mut open, mut stopped) = (pin!(gate.recv()), pin!(self.stopped.recv()));
        poll_fn(|context| {
            if stopped.as_mut().poll(context).is_ready() {
                let error = DbError::new(Stage::Statement, "Query execution was interrupted");
                return Poll::Ready(Err(error.with_kind(ErrorKind::Cancelled)));
            }
            open.as_mut().poll(context).map(|_| Ok(()))
        })
        .await
    }
}

#[async_trait]
impl Session for SampleSession {
    fn server(&self) -> &ServerInfo {
        &self.info
    }

    fn canceller(&self) -> Arc<dyn Canceller> {
        self.cancel.clone()
    }

    async fn run(
        &mut self,
        statement: Statement,
        limits: Limits,
        out: ResultSink,
    ) -> Result<RunSummary, DbError> {
        while self.stopped.try_recv().is_ok() {}
        *lock(&self.cancel.running) = Some(statement.run);
        let result = self.answer(&statement, limits, &out).await;
        *lock(&self.cancel.running) = None;
        result
    }

    async fn plan(
        &mut self,
        statement: Statement,
        _: PlanGuard,
        limits: Limits,
        out: ResultSink,
    ) -> Result<RunSummary, DbError> {
        self.run(statement, limits, out).await
    }

    async fn origins(&mut self, origins: &[Origin]) -> Result<Vec<Option<SourceColumn>>, DbError> {
        let name = |origin: &Origin| match origin {
            Origin::Named(source) => Some(source.clone()),
            Origin::Numbered { .. } => None,
        };
        Ok(origins.iter().map(name).collect())
    }

    fn in_transaction(&self) -> bool {
        self.in_transaction
    }

    fn transaction_failed(&self) -> bool {
        self.failed
    }

    async fn context(&mut self) -> Result<SessionContext, DbError> {
        let settings = self.info.settings.clone();
        Ok(SessionContext { current_schema: self.schema.clone(), settings })
    }

    async fn use_schema(&mut self, schema: &str) -> Result<(), DbError> {
        if self.failed {
            return Err(in_failed_transaction());
        }
        self.schema = Some(schema.into());
        Ok(())
    }

    async fn introspect(
        &mut self,
        step: IntrospectStep,
        scope: IntrospectScope,
    ) -> Result<CatalogDelta, DbError> {
        let gate = self.server.with(|state| state.gate.clone());
        if let (Some(gate), IntrospectStep::Structure) = (gate, step) {
            let _ = gate.recv().await;
        }
        if let Some(error) = self.server.with(|state| state.unreadable.clone()) {
            return Err(error);
        }
        let mut found = self.server.with(|state| state.schemas.clone());
        if let (IntrospectStep::Source, IntrospectScope::Object { schema, object }) = (step, &scope)
        {
            let text = format!("CREATE VIEW {} AS SELECT 1", object.name);
            let (schema, object) = (schema.clone(), object.clone());
            found.changes = vec![SchemaChange::Source { schema, object, text }];
            return Ok(found);
        }
        if step == IntrospectStep::Names {
            let names = found.changes.iter().filter_map(|change| match change {
                SchemaChange::Structure(def) => Some(SchemaNames {
                    name: def.name.clone(),
                    objects: def.objects.iter().map(ObjectDef::object_name).collect(),
                }),
                _ => None,
            });
            found.changes = vec![SchemaChange::Names(names.collect())];
            return Ok(found);
        }
        let (IntrospectScope::Schema(wanted) | IntrospectScope::Object { schema: wanted, .. }) =
            &scope
        else {
            return Ok(found);
        };
        found
            .changes
            .retain(|change| matches!(change, SchemaChange::Structure(def) if def.name == *wanted));
        Ok(found)
    }

    async fn ping(&mut self) -> Result<(), DbError> {
        Ok(())
    }

    async fn close(self: Box<Self>) {}
}
