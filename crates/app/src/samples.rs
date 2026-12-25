//! A database server that exists only in memory, for tests and pictures of
//! front ends, which may not reach the database layer themselves.

use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use raptor_catalog::{
    CatalogDelta, ColumnDef, ObjectDef, ObjectKind, ParameterDef, ParameterMode, SchemaChange,
    SchemaNames, test_support,
};
use raptor_db::{
    Canceller, Capabilities, ConnectSpec, ConnectionUri, DbError, Engine, IntrospectScope,
    IntrospectStep, Limits, ResultSink, Route, RunSummary, ServerInfo, Session, Stage, Statement,
    UriError, mysql::MySqlEngine, secrecy::ExposeSecret, ssh::SshFiles,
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
    /// Reading a schema waits until this channel is closed.
    pub gate: Option<async_channel::Receiver<()>>,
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

    fn read_uri(&self, uri: &str) -> Result<ConnectionUri, UriError> {
        self.mysql.read_uri(uri)
    }

    fn write_uri(&self, settings: &ConnectionUri) -> Option<String> {
        self.mysql.write_uri(settings)
    }

    async fn connect(&self, spec: &ConnectSpec, _: Route) -> Result<Box<dyn Session>, DbError> {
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
        Ok(Box::new(SampleSession { server: self.clone(), info }))
    }
}

struct SampleSession {
    server: SampleServer,
    info: ServerInfo,
}

struct Nothing;

#[async_trait]
impl Canceller for Nothing {
    async fn cancel(&self, _: raptor_db::RunId) -> Result<(), DbError> {
        Ok(())
    }
}

#[async_trait]
impl Session for SampleSession {
    fn server(&self) -> &ServerInfo {
        &self.info
    }

    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(Nothing)
    }

    async fn run(&mut self, _: Statement, _: Limits, _: ResultSink) -> Result<RunSummary, DbError> {
        Ok(RunSummary::default())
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
