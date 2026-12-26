use std::{fmt, sync::Arc};

use async_trait::async_trait;
use raptor_catalog::{CatalogDelta, ObjectName, ServerSettings};
use serde::{Deserialize, Serialize};

use crate::{
    ConnectSpec, ConnectionUri, DbError, Limits, Origin, Plan, ResultSink, Route, RunSummary,
    SourceColumn, Stage, UriError,
};

/// A kind of database server.
#[async_trait]
pub trait Engine: Send + Sync {
    /// What this engine supports. The app asks this, never the engine's name.
    fn capabilities(&self) -> &Capabilities;

    /// Whether a URI is for this engine, judging by how it starts.
    fn owns_uri(&self, _uri: &str) -> bool {
        false
    }

    /// Reads a connection URI in the form that this engine's users know.
    fn read_uri(&self, _uri: &str) -> Result<ConnectionUri, UriError> {
        Err(UriError("This kind of database has no connection URIs here.".into()))
    }

    /// Writes such a URI, always without the password.
    fn write_uri(&self, _settings: &ConnectionUri) -> Option<String> {
        None
    }

    /// Writes the statement that asks for the plan of another (EXP-1). If it is to
    /// be measured, the server runs that one. With `generic`, parameters stay open.
    /// `None` if this engine has no plans here.
    fn explain(&self, _statement: &str, _measured: bool, _generic: bool) -> Option<String> {
        None
    }

    /// Reads the answer to such a statement. `None` if it makes no sense here,
    /// which is no error (EXP-3).
    fn read_plan(&self, _answer: &str) -> Option<Plan> {
        None
    }

    /// Opens a session. It keeps `route` for as long as it lives.
    async fn connect(&self, spec: &ConnectSpec, route: Route) -> Result<Box<dyn Session>, DbError>;
}

/// One login to a server. Runs one statement at a time.
#[async_trait]
pub trait Session: Send {
    /// What the server said about itself at login.
    fn server(&self) -> &ServerInfo;

    /// A handle that can cancel while [`run`](Self::run) is busy.
    fn canceller(&self) -> Arc<dyn Canceller>;

    /// Runs one statement and sends its results to `out` as they arrive.
    ///
    /// Reading slows down when `out` is full (CNC-4). On return, whatever the
    /// outcome, the session is ready for the next statement or the error says
    /// that the connection is lost.
    async fn run(
        &mut self,
        statement: Statement,
        limits: Limits,
        out: ResultSink,
    ) -> Result<RunSummary, DbError>;

    /// Runs a statement that asks for a plan without measuring it, in a way that
    /// keeps the server from writing anything while it plans. Fails if that cannot
    /// be promised. The session is afterwards as it was.
    async fn plan(
        &mut self,
        _statement: Statement,
        _guard: PlanGuard,
        _limits: Limits,
        _out: ResultSink,
    ) -> Result<RunSummary, DbError> {
        Err(DbError::new(Stage::Statement, "Plans are not available for this kind of database."))
    }

    /// Says which columns these are now. `None` if there is no such column, or if
    /// it is not certain. May ask the server, so call it only when somebody needs
    /// it, and in the session that has read the result: temporary tables are known
    /// only there.
    async fn origins(&mut self, origins: &[Origin]) -> Result<Vec<Option<SourceColumn>>, DbError> {
        Ok(vec![None; origins.len()])
    }

    /// Makes sure that an error or a cancel from now on does not end the user's open
    /// transaction, for a statement that the user has not written. Always call
    /// [`unshield`](Self::unshield) afterwards.
    async fn shield(&mut self) -> Result<(), DbError> {
        Ok(())
    }

    /// Ends what [`shield`](Self::shield) began. `failed` takes back what came since.
    /// If this fails, the connection is lost.
    async fn unshield(&mut self, _failed: bool) -> Result<(), DbError> {
        Ok(())
    }

    /// Whether a transaction is open, as of the last statement, failed or not.
    fn in_transaction(&self) -> bool {
        false
    }

    /// Whether the open transaction has failed, so that the server refuses everything
    /// until it is rolled back.
    fn transaction_failed(&self) -> bool {
        false
    }

    /// Asks the server what statements may have changed about this session.
    /// Later statements see no other traces of it.
    async fn context(&mut self) -> Result<SessionContext, DbError> {
        Ok(SessionContext { current_schema: None, settings: self.server().settings.clone() })
    }

    /// Changes the default schema.
    async fn use_schema(&mut self, _schema: &str) -> Result<(), DbError> {
        Ok(())
    }

    /// Reads part of the schema.
    async fn introspect(
        &mut self,
        step: IntrospectStep,
        scope: IntrospectScope,
    ) -> Result<CatalogDelta, DbError>;

    /// Checks that the connection still works.
    async fn ping(&mut self) -> Result<(), DbError>;

    /// Says goodbye to the server. Dropping a session closes it too, less politely.
    async fn close(self: Box<Self>);
}

/// What a server says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerInfo {
    /// The settings that change how SQL is read.
    pub settings: ServerSettings,
    /// The version as the server writes it.
    pub version_text: String,
    /// Names this session on the server, for cancelling.
    pub connection_id: u64,
    /// Whether the connection is encrypted.
    pub encrypted: bool,
}

/// What a statement in a session means, besides its text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionContext {
    /// Where names without a schema are looked up.
    pub current_schema: Option<String>,
    /// The settings that change how SQL is read, as they are now.
    pub settings: ServerSettings,
}

/// Cancels what a session is running, from another task.
#[async_trait]
pub trait Canceller: Send + Sync {
    /// Stops `run`, and waits until it has ended. Does nothing if it has ended
    /// already (RUN-4). Fails with [`StillRunning`](crate::ErrorKind::StillRunning)
    /// if the server takes too long; the run may still end later (RUN-6).
    async fn cancel(&self, run: RunId) -> Result<(), DbError>;
}

/// Names one execution, so that a late cancel cannot hit the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RunId(pub u64);

/// A single statement to run (CON-8).
#[derive(Clone, PartialEq, Eq)]
pub struct Statement {
    /// Names this execution.
    pub run: RunId,
    /// The text to send.
    pub text: String,
    /// What to do with a limit on its rows.
    pub row_limit: RowLimitUse,
    /// The next statement asks how many rows this one has changed. So nothing may
    /// come after it, not even a question about its warnings.
    pub counted: bool,
}

/// What is known about a statement that is to be planned and must not write.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PlanGuard {
    /// Its text only reads. What a view in it does cannot be seen there.
    pub reads: bool,
    /// The user has agreed that functions in it may run. Then there is no plan
    /// unless the server is kept from writing.
    pub functions: bool,
    /// Every name in it, without quotes.
    pub names: Vec<String>,
}

impl fmt::Debug for PlanGuard {
    /// Leaves out the names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlanGuard").field("reads", &self.reads).finish_non_exhaustive()
    }
}

/// How a limit on rows is applied to a statement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RowLimitUse {
    /// Cut the result.
    #[default]
    Cut,
    /// Leave the result alone: it has a `LIMIT` of its own, or is not a query.
    Ignore,
    /// Also make sure that the server does not know of any limit, because it
    /// would change what the statement does.
    Lift,
}

impl fmt::Debug for Statement {
    /// Leaves out the text, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Statement").field("run", &self.run).finish_non_exhaustive()
    }
}

/// What an engine supports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// The name to show the user. Never branch on it.
    pub display_name: String,
    /// The port to fill in for a new connection.
    pub default_port: u16,
    /// A session sees one database of the server, so a profile must name it.
    pub databases: bool,
    /// Tables are grouped in schemas.
    pub schemas: bool,
    /// Tables can declare foreign keys.
    pub foreign_keys: bool,
    /// It has stored procedures and functions.
    pub routines: bool,
    /// It has triggers.
    pub triggers: bool,
    /// Several statements can form a transaction.
    pub transactions: bool,
    /// What it shows the plan of.
    pub explain: Explains,
    /// It can keep the plan of any statement from writing, also in an open
    /// transaction. Otherwise it can do so only for a query outside of one.
    pub guards_every_plan: bool,
}

/// Which plans a kind of server shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Explains {
    /// None.
    #[default]
    Nothing,
    /// Of any statement, and it measures queries only.
    MeasuresQueries,
    /// Of any statement, and it measures all of them.
    MeasuresAll,
}

/// Which details to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IntrospectStep {
    /// Server settings, and the names of schemas and their objects.
    Names,
    /// Columns, keys, indexes and parameters.
    Structure,
    /// The definition of a view, routine or trigger.
    Source,
}

/// How much to read.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IntrospectScope {
    /// Every schema the user can see.
    AllSchemas,
    /// One schema.
    Schema(String),
    /// One object.
    Object {
        /// The schema that holds it.
        schema: String,
        /// The object.
        object: ObjectName,
    },
}
