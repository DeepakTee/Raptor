//! PostgreSQL 9.0 and later. Its types, error codes and system tables stay in
//! here.

mod columns;
mod error;
mod introspect;
mod run;
mod session;
mod tls;
mod wire;

use async_trait::async_trait;

use crate::{Capabilities, ConnectSpec, DbError, Engine, Route, Session};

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
            },
        }
    }
}

#[async_trait]
impl Engine for PostgresEngine {
    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn connect(&self, spec: &ConnectSpec, route: Route) -> Result<Box<dyn Session>, DbError> {
        Ok(Box::new(session::PostgresSession::connect(spec, route).await?))
    }
}
