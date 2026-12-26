//! MySQL 8.0 and later. Its types, error codes and system tables stay in here.

mod columns;
mod error;
mod introspect;
mod plan;
mod run;
mod session;
mod system;
pub mod uri;

use async_trait::async_trait;

use crate::{
    Capabilities, ConnectSpec, ConnectionUri, DbError, Engine, Explains, Plan, Route, Session,
    UriError, uri::starts_with_any,
};

/// The MySQL engine.
#[derive(Debug)]
pub struct MySqlEngine {
    capabilities: Capabilities,
}

impl Default for MySqlEngine {
    fn default() -> Self {
        Self {
            capabilities: Capabilities {
                display_name: "MySQL".into(),
                default_port: 3306,
                databases: false,
                schemas: true,
                foreign_keys: true,
                routines: true,
                triggers: true,
                transactions: true,
                explain: Explains::MeasuresQueries,
                guards_every_plan: false,
            },
        }
    }
}

#[async_trait]
impl Engine for MySqlEngine {
    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn owns_uri(&self, uri: &str) -> bool {
        starts_with_any(uri, &["jdbc:mysql:", "jdbc:mysql+", "mysql:", "mysql+"])
    }

    fn read_uri(&self, uri: &str) -> Result<ConnectionUri, UriError> {
        uri::parse(uri)
    }

    fn write_uri(&self, settings: &ConnectionUri) -> Option<String> {
        Some(uri::write(settings))
    }

    fn explain(&self, statement: &str, measured: bool, _: bool) -> Option<String> {
        Some(plan::statement(statement, measured))
    }

    fn read_plan(&self, answer: &str) -> Option<Plan> {
        plan::read(answer)
    }

    async fn connect(&self, spec: &ConnectSpec, route: Route) -> Result<Box<dyn Session>, DbError> {
        Ok(Box::new(session::MySqlSession::connect(spec, route).await?))
    }
}
