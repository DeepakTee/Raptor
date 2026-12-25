//! One login to a MySQL server.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use mysql_async::{Conn, OptsBuilder, Row, SslOpts, consts::StatusFlags, prelude::Queryable};
use raptor_catalog::{CatalogDelta, NameCase, ServerSettings};
use secrecy::ExposeSecret;

use super::{columns, error};
use crate::{
    Canceller, ConnectSpec, DbError, ErrorKind, IntrospectScope, IntrospectStep, Limits,
    ResultPart, ResultSink, Route, RowBatch, RunId, RunSummary, ServerInfo, Session, Stage,
    Statement, TlsMode,
};

/// Rows are sent on in groups of at most this many, or this many bytes.
const BATCH_ROWS: usize = 1024;
const BATCH_BYTES: usize = 1024 * 1024;
/// Notices a server that is gone, and keeps firewalls from forgetting us.
const KEEPALIVE: Duration = Duration::from_secs(30);

pub(super) struct MySqlSession {
    /// `None` once the connection is lost.
    conn: Option<Conn>,
    server: ServerInfo,
    /// How long the server may take to answer when it has nothing to do.
    patience: Duration,
    /// Keeps a tunnel open for as long as this session lives (CON-3).
    _route: Route,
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
            Ok(Self { conn: Some(conn), server, patience: spec.timeout, _route: route })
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
            sql_modes: modes.split(',').filter(|m| !m.is_empty()).map(str::to_uppercase).collect(),
        },
        version_text,
        connection_id,
        encrypted,
    })
}

#[async_trait]
impl Session for MySqlSession {
    fn server(&self) -> &ServerInfo {
        &self.server
    }

    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(NotYet)
    }

    async fn run(
        &mut self,
        statement: Statement,
        _limits: Limits,
        out: ResultSink,
    ) -> Result<RunSummary, DbError> {
        let conn = self.conn.as_mut().ok_or_else(gone)?;
        let result = stream(conn, &statement.text, &out).await.map_err(error::running);
        self.close_if_lost(&result);
        result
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

async fn stream(conn: &mut Conn, text: &str, out: &ResultSink) -> mysql_async::Result<RunSummary> {
    let started = Instant::now();
    let mut result = conn.query_iter(text).await?;
    let mut affected_rows = 0;
    // A procedure may return several results.
    while let Some(columns) = result.columns() {
        let mut batch = RowBatch::new(columns.len());
        if !columns.is_empty() {
            // Nobody listens any more: read on, to keep the connection usable.
            let _ =
                out.send(ResultPart::Columns(columns.iter().map(columns::meta).collect())).await;
        }
        while let Some(row) = result.next().await? {
            batch.push((0..columns.len()).map(|i| match row.as_ref(i) {
                Some(mysql_async::Value::Bytes(bytes)) => Some(&bytes[..]),
                _ => None,
            }));
            if batch.len() == BATCH_ROWS || batch.memory() >= BATCH_BYTES {
                let full = std::mem::replace(&mut batch, RowBatch::new(columns.len()));
                let _ = out.send(ResultPart::Rows(full)).await;
            }
        }
        if !batch.is_empty() {
            let _ = out.send(ResultPart::Rows(batch)).await;
        }
        if columns.is_empty() {
            affected_rows = result.affected_rows();
        }
    }
    drop(result);
    let status = conn.last_ok_packet().map(|ok| ok.status_flags()).unwrap_or(StatusFlags::empty());
    Ok(RunSummary {
        affected_rows,
        elapsed: started.elapsed(),
        in_transaction: status.contains(StatusFlags::SERVER_STATUS_IN_TRANS),
        ..RunSummary::default()
    })
}

/// Cancelling comes with M4-1.
struct NotYet;

#[async_trait]
impl Canceller for NotYet {
    async fn cancel(&self, _run: RunId) -> Result<(), DbError> {
        Err(DbError::new(Stage::Statement, "Cancelling is not built yet."))
    }
}
