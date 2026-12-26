//! One login to a MySQL server.

use std::{collections::HashMap, sync::Arc, time::Duration};

use async_trait::async_trait;
use mysql_async::{Conn, OptsBuilder, Row, SslOpts, from_row_opt, prelude::Queryable};
use raptor_catalog::{CatalogDelta, NameCase, ServerSettings, ServerVersion};
use secrecy::ExposeSecret;

use super::{
    error,
    run::{self, KillQuery, Settings},
};
use crate::{
    Canceller, ConnectSpec, DbError, ErrorKind, IntrospectScope, IntrospectStep, Limits, Origin,
    PlanGuard, ResultSink, Route, RunSummary, ServerInfo, Session, SessionContext, SourceColumn,
    Stage, Statement, TlsMode,
    control::{Control, Stopper},
};

/// Notices a server that is gone, and keeps firewalls from forgetting us.
const KEEPALIVE: Duration = Duration::from_secs(30);

pub(super) struct MySqlSession {
    /// `None` once the connection is lost.
    conn: Option<Conn>,
    server: ServerInfo,
    /// How long the server may take to answer when it has nothing to do.
    patience: Duration,
    /// For whoever stops a statement. Also keeps the route open.
    control: Arc<Control>,
    settings: Settings,
}

impl MySqlSession {
    pub async fn connect(spec: &ConnectSpec, route: Route) -> Result<Self, DbError> {
        if let (true, Some(file)) = (spec.tls.mode != TlsMode::Off, &spec.tls.ca_file)
            && tokio::fs::File::open(file).await.is_err()
        {
            return Err(error::no_authority());
        }
        let work = async {
            let mut conn = Conn::new(options(spec, &route)).await.map_err(error::connecting)?;
            let server = log_in(&mut conn, spec).await?;
            let (id, patience) = (server.connection_id, spec.timeout);
            let killer = KillQuery::new(options(spec, &route), id);
            let control = Control::new(Box::new(killer), patience, route);
            let settings = Settings::default();
            Ok(Self { conn: Some(conn), server, patience, control, settings })
        };
        crate::timeout(spec.timeout, work).await.unwrap_or_else(|| {
            Err(DbError::new(Stage::DatabaseReach, "The server did not answer in time.")
                .with_kind(ErrorKind::TimedOut))
        })
    }

    /// Runs one of our own statements and reads all of its rows.
    pub async fn query(&mut self, text: &str) -> Result<Vec<Row>, DbError> {
        let conn = self.conn.as_mut().ok_or_else(gone)?;
        let result = conn.query(text).await.map_err(error::running);
        self.close_if_lost(&result);
        result
    }

    /// Whether one of these names is a view that the statement could mean.
    async fn has_view(&mut self, names: &[String]) -> Result<bool, DbError> {
        let mut names: Vec<_> = names.iter().map(|name| name.to_lowercase()).collect();
        names.sort_unstable();
        names.dedup();
        if names.is_empty() {
            return Ok(false);
        }
        let marks = vec!["?"; names.len()].join(", ");
        let text = format!(
            "SELECT COUNT(*) FROM information_schema.tables WHERE table_type = 'VIEW' \
             AND LOWER(table_name) IN ({marks}) \
             AND (table_schema = DATABASE() OR LOWER(table_schema) IN ({marks}))"
        );
        let values: Vec<_> = names.iter().chain(&names).map(mysql_async::Value::from).collect();
        let conn = self.conn.as_mut().ok_or_else(gone)?;
        let found = conn.exec_first::<u64, _, _>(text, values).await.map_err(error::running);
        self.close_if_lost(&found);
        Ok(found?.unwrap_or_default() > 0)
    }

    /// Whether a name means a table or view that every session sees. No other
    /// statement tells: `information_schema` leaves temporary tables out.
    async fn is_lasting(&mut self, schema: &str, table: &str) -> Result<bool, DbError> {
        let text = format!("SHOW CREATE TABLE {}.{}", quote_name(schema), quote_name(table));
        match self.query(&text).await {
            Ok(rows) => {
                let text = rows.first().and_then(|row| row.get_opt::<String, _>(1)?.ok());
                Ok(text.is_some_and(|text| !text.starts_with("CREATE TEMPORARY ")))
            }
            Err(error) if error.kind == ErrorKind::ConnectionLost => Err(error),
            // It is gone, or the user may not see it.
            Err(_) => Ok(false),
        }
    }

    /// Whether plans come in the newer JSON, which says nothing about writes.
    async fn has_new_json(&mut self) -> Result<bool, DbError> {
        // The setting exists since 8.3.
        if self.server.settings.version < ServerVersion::new(8, 3, 0) {
            return Ok(false);
        }
        let row = self.query("SELECT @@SESSION.explain_json_format_version").await?;
        let version = row.into_iter().next().and_then(|row| from_row_opt::<u64>(row).ok());
        Ok(version == Some(2))
    }

    fn close_if_lost<T>(&mut self, result: &Result<T, DbError>) {
        if result.as_ref().is_err_and(|e| e.kind == ErrorKind::ConnectionLost) {
            self.conn = None;
        }
    }
}

/// What an old JSON plan has for an `UPDATE` or `DELETE`, and a new one has not.
const OLD_JSON: &str = "SET SESSION explain_json_format_version = 1";
const NEW_JSON: &str = "SET SESSION explain_json_format_version = 2";

fn quote_name(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

fn gone() -> DbError {
    DbError::new(Stage::Statement, "The connection to the server was lost.")
        .with_kind(ErrorKind::ConnectionLost)
}

fn options(spec: &ConnectSpec, route: &Route) -> OptsBuilder {
    let tls = match spec.tls.mode {
        TlsMode::Off => None,
        mode => {
            let unverified = mode == TlsMode::RequireUnverified;
            let authority = spec.tls.ca_file.clone().map(Into::into);
            Some(
                SslOpts::default()
                    .with_root_certs(authority.into_iter().collect())
                    .with_danger_accept_invalid_certs(unverified)
                    .with_danger_skip_domain_validation(unverified)
                    // Through a tunnel, `dial` is this Mac (CON-2).
                    .with_danger_tls_hostname_override(Some(route.verify_host.clone())),
            )
        }
    };
    // There is no handler for LOCAL INFILE, on purpose (CON-7).
    OptsBuilder::default()
        .ip_or_hostname(route.dial.host.clone())
        .tcp_port(route.dial.port)
        .tcp_keepalive(Some(KEEPALIVE))
        // The driver skips TLS on a Unix socket, and would switch to one (CON-1).
        .prefer_socket(false)
        .user(Some(spec.user.clone()))
        .pass(spec.password.as_ref().map(|p| p.expose_secret().to_owned()))
        .db_name(spec.default_schema.clone())
        .ssl_opts(tls)
}

/// Checks the connection and reads what everything else depends on.
async fn log_in(conn: &mut Conn, spec: &ConnectSpec) -> Result<ServerInfo, DbError> {
    let broken = || DbError::new(Stage::DatabaseLogin, "The server gave an unexpected answer.");
    let cipher: Option<Row> = conn
        .query_first("SHOW SESSION STATUS LIKE 'Ssl_cipher'")
        .await
        .map_err(error::connecting)?;
    let encrypted = cipher.and_then(|row| row.get::<String, _>(1)).is_some_and(|c| !c.is_empty());
    // The driver promises this already. A profile that needs TLS must not rely
    // on a promise (CON-1).
    if spec.tls.mode != TlsMode::Off && !encrypted {
        return Err(DbError::new(
            Stage::DatabaseReach,
            "The connection is not encrypted, and this profile needs it to be.",
        )
        .with_kind(ErrorKind::TlsRefused));
    }
    // The server's own default collation for utf8mb4, not the driver's old one.
    conn.query_drop("SET NAMES utf8mb4").await.map_err(error::connecting)?;
    if let Some(zone) = &spec.time_zone {
        let allowed = |c: char| c.is_ascii_alphanumeric() || "+-:/_".contains(c);
        if !zone.chars().all(allowed) {
            return Err(DbError::new(Stage::DatabaseLogin, "The time zone's name is not valid."));
        }
        conn.query_drop(format!("SET time_zone = '{zone}'")).await.map_err(error::connecting)?;
    }
    if spec.read_only {
        conn.query_drop("SET SESSION TRANSACTION READ ONLY").await.map_err(error::connecting)?;
    }
    // A proxy may give another id in the handshake (CON-6).
    let row: (u64, String, String, u8) = conn
        .query_first(
            "SELECT CONNECTION_ID(), VERSION(), @@SESSION.sql_mode, @@lower_case_table_names",
        )
        .await
        .map_err(error::connecting)?
        .ok_or_else(broken)?;
    let (connection_id, version_text, modes, name_case) = row;
    let version = version_text.parse().map_err(|_| broken())?;
    Ok(ServerInfo {
        settings: ServerSettings {
            version,
            name_case: match name_case {
                0 => NameCase::Sensitive,
                1 => NameCase::StoredLower,
                _ => NameCase::ComparedLower,
            },
            sql_modes: sql_modes(&modes),
        },
        version_text,
        connection_id,
        encrypted,
    })
}

fn sql_modes(text: &str) -> Vec<String> {
    text.split(',').filter(|mode| !mode.is_empty()).map(str::to_uppercase).collect()
}

#[async_trait]
impl Session for MySqlSession {
    fn server(&self) -> &ServerInfo {
        &self.server
    }

    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(Stopper(Arc::downgrade(&self.control)))
    }

    async fn run(
        &mut self,
        statement: Statement,
        limits: Limits,
        out: ResultSink,
    ) -> Result<RunSummary, DbError> {
        // If this work is stopped halfway, the connection closes with it.
        let conn = self.conn.take().ok_or_else(gone)?;
        let (conn, result) =
            run::run(conn, &self.control, &mut self.settings, &statement, limits, &out).await;
        self.conn = conn;
        result
    }

    /// The server runs some functions while it plans, also those that a view hides
    /// (seen on 8.0, 8.4 and 9.7). A transaction that only reads stops them. It
    /// cannot be had for the plan of a write, nor while another one is open. There,
    /// nothing with a view is planned: only a view could hide a function.
    async fn plan(
        &mut self,
        statement: Statement,
        guard: PlanGuard,
        limits: Limits,
        out: ResultSink,
    ) -> Result<RunSummary, DbError> {
        let shielded = (guard.reads || guard.functions) && !self.in_transaction();
        let mut after = Vec::new();
        if shielded {
            // Only for what comes next. `START TRANSACTION` would end the user's
            // `LOCK TABLES`.
            self.query("SET TRANSACTION READ ONLY").await?;
            // Also takes the setting back if the statement never began.
            after.push("ROLLBACK AND NO CHAIN NO RELEASE");
        } else {
            if guard.functions {
                let text = "MySQL can run functions while it plans. Raptor cannot keep them from \
                            changing data in an open transaction, so there is no plan.";
                return Err(DbError::new(Stage::Statement, text));
            }
            if self.has_view(&guard.names).await? {
                let reason = if guard.reads { "in an open transaction" } else { "for a write" };
                let text = format!(
                    "This reads a view, and MySQL can run functions of a view while it plans. \
                     Raptor cannot prevent that {reason}, so there is no plan."
                );
                return Err(DbError::new(Stage::Statement, text));
            }
            if !guard.reads && self.has_new_json().await? {
                self.query(OLD_JSON).await?;
                after.push(NEW_JSON);
            }
        }
        let result = self.run(statement, limits, out).await;
        for text in after {
            if self.conn.is_some() && self.query(text).await.is_err() {
                // The session could be left where it only reads.
                self.conn = None;
                return Err(gone());
            }
        }
        if shielded {
            self.settings.in_transaction = false;
        }
        result.map(|summary| RunSummary { in_transaction: self.in_transaction(), ..summary })
    }

    /// The names came with the result. But a temporary table hides a table with the
    /// same name, and the server sends the same for both.
    async fn origins(&mut self, origins: &[Origin]) -> Result<Vec<Option<SourceColumn>>, DbError> {
        let mut lasting = HashMap::new();
        let mut found = Vec::with_capacity(origins.len());
        for origin in origins {
            let Origin::Named(names) = origin else {
                found.push(None);
                continue;
            };
            let table = (names.schema.clone(), names.table.clone());
            let lasts = match lasting.get(&table) {
                Some(lasts) => *lasts,
                None => {
                    let lasts = self.is_lasting(&table.0, &table.1).await?;
                    lasting.insert(table, lasts);
                    lasts
                }
            };
            found.push(lasts.then(|| names.clone()));
        }
        Ok(found)
    }

    fn in_transaction(&self) -> bool {
        self.settings.in_transaction && self.conn.is_some()
    }

    async fn context(&mut self) -> Result<SessionContext, DbError> {
        let text = "SELECT DATABASE(), @@SESSION.sql_mode";
        let row = self.query(text).await?.into_iter().next();
        let found: Option<(Option<String>, String)> = row.and_then(|r| from_row_opt(r).ok());
        let (current_schema, modes) = found.ok_or_else(|| {
            DbError::new(Stage::Statement, "The server gave an unexpected answer.")
        })?;
        self.server.settings.sql_modes = sql_modes(&modes);
        Ok(SessionContext { current_schema, settings: self.server.settings.clone() })
    }

    async fn use_schema(&mut self, schema: &str) -> Result<(), DbError> {
        self.query(&format!("USE {}", quote_name(schema))).await.map(drop)
    }

    async fn introspect(
        &mut self,
        step: IntrospectStep,
        scope: IntrospectScope,
    ) -> Result<CatalogDelta, DbError> {
        super::introspect::introspect(self, step, scope).await
    }

    async fn ping(&mut self) -> Result<(), DbError> {
        let conn = self.conn.as_mut().ok_or_else(gone)?;
        // Without an answer the network is gone, though nothing says so.
        let result = crate::timeout(self.patience, conn.ping()).await;
        let result = result.map_or_else(|| Err(gone()), |r| r.map_err(error::running));
        self.close_if_lost(&result);
        result
    }

    async fn close(mut self: Box<Self>) {
        if let Some(conn) = self.conn.take() {
            // The server notices a closed connection anyway.
            let _ = conn.disconnect().await;
        }
    }
}
