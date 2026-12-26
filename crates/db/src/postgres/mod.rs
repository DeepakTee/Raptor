//! PostgreSQL 9.0 and later. Its types, error codes and system tables stay in
//! here.

mod columns;
mod error;
mod introspect;
mod plan;
mod run;
mod session;
mod tls;
pub mod uri;
mod wire;

use async_trait::async_trait;

use crate::{
    Capabilities, ConnectSpec, ConnectionUri, DbError, Engine, Explains, Plan, Route, Session,
    UriError, uri::starts_with_any,
};

/// The PostgreSQL engine.
#[derive(Debug)]
pub struct PostgresEngine {
    capabilities: Capabilities,
}

impl Default for PostgresEngine {
    fn default() -> Self {
        Self {
            capabilities: Capabilities {
                display_name: "PostgreSQL".into(),
                default_port: 5432,
                databases: true,
                schemas: true,
                foreign_keys: true,
                routines: true,
                triggers: true,
                transactions: true,
                explain: Explains::MeasuresAll,
                guards_every_plan: true,
            },
        }
    }
}

#[async_trait]
impl Engine for PostgresEngine {
    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn owns_uri(&self, uri: &str) -> bool {
        starts_with_any(uri, &["jdbc:postgresql:", "postgresql:", "postgres:"])
    }

    fn read_uri(&self, uri: &str) -> Result<ConnectionUri, UriError> {
        uri::parse(uri)
    }

    fn write_uri(&self, settings: &ConnectionUri) -> Option<String> {
        Some(uri::write(settings))
    }

    fn explain(&self, statement: &str, measured: bool, generic: bool) -> Option<String> {
        Some(plan::statement(statement, measured, generic))
    }

    fn read_plan(&self, answer: &str) -> Option<Plan> {
        plan::read(answer)
    }

    async fn connect(&self, spec: &ConnectSpec, route: Route) -> Result<Box<dyn Session>, DbError> {
        Ok(Box::new(session::PostgresSession::connect(spec, route).await?))
    }
}
