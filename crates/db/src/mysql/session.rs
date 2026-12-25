//! One login to a MySQL server.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use mysql_async::{Conn, OptsBuilder, Row, SslOpts, from_row_opt, prelude::Queryable};
use raptor_catalog::{CatalogDelta, NameCase, ServerSettings};
use secrecy::ExposeSecret;

use super::{
    error,
    run::{self, KillQuery, Settings},
};
use crate::{
    Canceller, ConnectSpec, DbError, ErrorKind, IntrospectScope, IntrospectStep, Limits,
    ResultSink, Route, RunSummary, ServerInfo, Session, SessionContext, Stage, Statement, TlsMode,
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

    fn close_if_lost<T>(&mut self, result: &Result<T, DbError>) {
        if result.as_ref().is_err_and(|e| e.kind == ErrorKind::ConnectionLost) {
            self.conn = None;
        }
    }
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
        self.query(&format!("USE `{}`", schema.replace('`', "``"))).await.map(drop)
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
