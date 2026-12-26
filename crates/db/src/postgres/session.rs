//! One login to a PostgreSQL server.

use std::{collections::HashMap, io, sync::Arc};

use async_trait::async_trait;
use fallible_iterator::FallibleIterator;
use postgres_protocol::message::{backend::Message, frontend};
use raptor_catalog::{CatalogDelta, NameCase, ServerSettings, ServerVersion};

use super::{
    error,
    run::{self, CancelRequest, Settings},
    wire::{ServerMessage, Wire},
};
use crate::{
    Canceller, ConnectSpec, DbError, ErrorKind, IntrospectScope, IntrospectStep, Limits, Origin,
    PlanGuard, ResultSink, Route, RunSummary, ServerInfo, Session, SessionContext, SourceColumn,
    Stage, Statement, TlsMode,
    control::{Control, Stopper},
};

/// The oldest server that this was written for.
const OLDEST: ServerVersion = ServerVersion::new(9, 0, 0);
/// A mode of ours: `\` escapes in a text without `E`, as in old servers and
/// those with `standard_conforming_strings = off`.
const BACKSLASH_ESCAPES: &str = "BACKSLASH_ESCAPES";

/// The values of a row, all as text.
pub(super) type Row = Vec<Option<String>>;

pub(super) struct PostgresSession {
    /// `None` once the connection is lost.
    wire: Option<Wire>,
    server: ServerInfo,
    /// For whoever stops a statement. Also keeps the route open.
    control: Arc<Control>,
    settings: Settings,
    /// There is a savepoint of ours.
    shielded: bool,
}

impl PostgresSession {
    pub async fn connect(spec: &ConnectSpec, route: Route) -> Result<Self, DbError> {
        if let (true, Some(file)) = (spec.tls.mode != TlsMode::Off, &spec.tls.ca_file)
            && tokio::fs::File::open(file).await.is_err()
        {
            return Err(error::no_authority());
        }
        let work = async {
            let mut wire = Wire::open(&route, &spec.tls).await.map_err(error::connecting)?;
            // Without a database the server uses the one named like the user.
            let database = spec.database.as_deref().unwrap_or(&spec.user);
            let login = wire.log_in(&spec.user, spec.password.as_ref(), database).await;
            let key = login.map_err(error::connecting)?;
            let process = u64::from(key.process.unsigned_abs());
            let server = prepare(&mut wire, spec, process).await?;
            let types = types(&mut wire).await?;
            let killer = CancelRequest { route: route.clone(), tls: spec.tls.clone(), key };
            let control = Control::new(Box::new(killer), spec.timeout, route);
            let settings = Settings { in_transaction: false, types };
            Ok(Self { wire: Some(wire), server, control, settings, shielded: false })
        };
        crate::timeout(spec.timeout, work).await.unwrap_or_else(|| {
            Err(DbError::new(Stage::DatabaseReach, "The server did not answer in time.")
                .with_kind(ErrorKind::TimedOut))
        })
    }

    /// Runs one of our own statements and reads all of its rows.
    pub async fn query(&mut self, text: &str) -> Result<Vec<Row>, DbError> {
        without_zero(text)?;
        // If this is stopped halfway, the connection closes with it.
        let mut wire = self.wire.take().ok_or_else(error::lost)?;
        let result = query(&mut wire, text).await;
        if !result.as_ref().is_err_and(|e| e.kind == ErrorKind::ConnectionLost) {
            self.wire = Some(wire);
        }
        result
    }
}

/// The protocol ends a text at a zero byte, so such a text cannot be sent. That says
/// nothing about the connection.
fn without_zero(text: &str) -> Result<(), DbError> {
    let Some(position) = text.find('\0') else { return Ok(()) };
    let text = "The statement holds a zero byte, which PostgreSQL cannot read. Nothing was sent.";
    Err(DbError { position: Some(position), ..DbError::new(Stage::Statement, text) })
}

async fn query(wire: &mut Wire, text: &str) -> Result<Vec<Row>, DbError> {
    match read(wire, text).await {
        Ok(Ok(rows)) => Ok(rows),
        Ok(Err(message)) => Err(error::running(message, text)),
        Err(_) => Err(error::lost()),
    }
}

async fn read(wire: &mut Wire, text: &str) -> io::Result<Result<Vec<Row>, ServerMessage>> {
    wire.send(|out| frontend::query(text, out)).await?;
    let mut rows = Vec::new();
    let mut failed = None;
    loop {
        match wire.next().await? {
            Message::DataRow(body) => {
                let buffer = body.buffer();
                let values = body.ranges().map(|range| {
                    let bytes = range.and_then(|range| buffer.get(range));
                    Ok(bytes.map(|b| String::from_utf8_lossy(b).into_owned()))
                });
                rows.push(values.collect()?);
            }
            Message::ErrorResponse(body) => failed = Some(ServerMessage::read(body.fields())?),
            Message::ReadyForQuery(_) => return Ok(failed.map_or(Ok(rows), Err)),
            _ => {}
        }
    }
}

/// A text as a literal, however the server reads `\`.
pub(super) fn quote(text: &str) -> String {
    let doubled = text.replace('\'', "''");
    if doubled.contains('\\') {
        format!("E'{}'", doubled.replace('\\', "\\\\"))
    } else {
        format!("'{doubled}'")
    }
}

pub(super) fn quote_name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Sets up a new session, and reads what everything else depends on.
async fn prepare(wire: &mut Wire, spec: &ConnectSpec, process: u64) -> Result<ServerInfo, DbError> {
    let at_login = |error: DbError| DbError { stage: Stage::DatabaseLogin, ..error };
    // Every digit of a float, bytes as hex, and dates that sort.
    let mut setup =
        "SET extra_float_digits = 3; SET bytea_output = hex; SET datestyle = ISO".to_owned();
    if let Some(zone) = &spec.time_zone {
        let allowed = |c: char| c.is_ascii_alphanumeric() || "+-:/_".contains(c);
        if !zone.chars().all(allowed) {
            return Err(DbError::new(Stage::DatabaseLogin, "The time zone's name is not valid."));
        }
        // As in MySQL, `+01:00` is east of Greenwich. As the name of a time zone,
        // PostgreSQL would take it for west.
        setup += &if zone.starts_with(['+', '-']) && zone.contains(':') {
            format!("; SET TIME ZONE INTERVAL '{zone}' HOUR TO MINUTE")
        } else {
            format!("; SET TIME ZONE '{zone}'")
        };
    }
    if spec.read_only {
        setup += "; SET default_transaction_read_only = on";
    }
    query(wire, &setup).await.map_err(at_login)?;
    if let Some(schema) = &spec.default_schema {
        use_schema(wire, schema).await.map_err(at_login)?;
    }
    let text = "SELECT current_setting('server_version_num'), current_setting('server_version'),
                  current_setting('standard_conforming_strings')";
    let row = query(wire, text).await.map_err(at_login)?.into_iter().next().unwrap_or_default();
    let mut values = row.into_iter().map(Option::unwrap_or_default);
    let mut next = || values.next().unwrap_or_default();
    let (number, version_text, standard) = (next(), next(), next());
    let version = version(&number).ok_or_else(|| {
        DbError::new(Stage::DatabaseLogin, "The server gave an unexpected answer.")
    })?;
    if version < OLDEST {
        let text = format!("This is PostgreSQL {version_text}. Raptor needs 9.0 or later.");
        return Err(DbError::new(Stage::DatabaseLogin, text));
    }
    Ok(ServerInfo {
        settings: ServerSettings {
            version,
            // Names are compared as they are, after those without quotes were
            // turned into small letters. That is up to the query language.
            name_case: NameCase::Sensitive,
            sql_modes: modes(&standard),
        },
        version_text,
        connection_id: process,
        encrypted: wire.encrypted,
    })
}

fn modes(standard_conforming_strings: &str) -> Vec<String> {
    let old = standard_conforming_strings == "off";
    old.then(|| BACKSLASH_ESCAPES.to_owned()).into_iter().collect()
}

/// Reads `90623` as 9.6.23, and `180001` as 18.1.
fn version(number: &str) -> Option<ServerVersion> {
    let number: u32 = number.parse().ok()?;
    let part = |n: u32| u16::try_from(n).ok();
    let (major, middle, last) = (number / 10_000, number / 100 % 100, number % 100);
    Some(if major >= 10 {
        ServerVersion::new(part(major)?, part(number % 10_000)?, 0)
    } else {
        ServerVersion::new(part(major)?, part(middle)?, part(last)?)
    })
}

/// Looks names up in a schema first, and then in `public`, where extensions
/// usually are.
async fn use_schema(wire: &mut Wire, schema: &str) -> Result<(), DbError> {
    let known = format!("SELECT 1 FROM pg_namespace WHERE nspname = {}", quote(schema));
    if query(wire, &known).await?.is_empty() {
        // The server itself would accept any name.
        return Err(DbError::new(Stage::Statement, format!("There is no schema `{schema}`.")));
    }
    let more = if schema == "public" { "" } else { ", public" };
    query(wire, &format!("SET search_path = {}{more}", quote_name(schema))).await.map(drop)
}

/// The names of all types, for the headers of results.
async fn types(wire: &mut Wire) -> Result<HashMap<u32, String>, DbError> {
    let text = "SELECT oid, format_type(oid, NULL) FROM pg_type WHERE typtype <> 'c'";
    let rows = query(wire, text).await?.into_iter();
    let read = |row: Row| {
        let mut row = row.into_iter().flatten();
        Some((row.next()?.parse().ok()?, row.next()?))
    };
    Ok(rows.filter_map(read).collect())
}

#[async_trait]
impl Session for PostgresSession {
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
        without_zero(&statement.text)?;
        // If this work is stopped halfway, the connection closes with it.
        let wire = self.wire.take().ok_or_else(error::lost)?;
        let (wire, result) =
            run::run(wire, &self.control, &mut self.settings, &statement, limits, &out).await;
        self.wire = wire;
        result
    }

    /// In a transaction that only reads. If the user has one open, a savepoint takes
    /// back the setting, and an error does not end the transaction.
    async fn plan(
        &mut self,
        statement: Statement,
        _: PlanGuard,
        limits: Limits,
        out: ResultSink,
    ) -> Result<RunSummary, DbError> {
        let open = self.in_transaction();
        let (before, after) = if open {
            (
                "SAVEPOINT raptor_explain; SET LOCAL transaction_read_only = on",
                "ROLLBACK TO SAVEPOINT raptor_explain; RELEASE SAVEPOINT raptor_explain",
            )
        } else {
            ("BEGIN READ ONLY", "ROLLBACK")
        };
        self.query(before).await?;
        let mut result = self.run(statement, limits, out).await;
        if self.wire.is_some() {
            if self.query(after).await.is_err() {
                // The session could be left where it only reads.
                self.wire = None;
                return Err(error::lost());
            }
            self.settings.in_transaction = open;
        }
        if let Ok(summary) = &mut result {
            summary.in_transaction = open;
        }
        result
    }

    async fn origins(&mut self, origins: &[Origin]) -> Result<Vec<Option<SourceColumn>>, DbError> {
        let numbers = origins.iter().filter_map(|origin| match origin {
            Origin::Numbered { table, column } => Some(format!("({table}, {column})")),
            Origin::Named(_) => None,
        });
        let numbers: Vec<_> = numbers.collect();
        let mut found = HashMap::new();
        if !numbers.is_empty() {
            // Not `regclass`, which leaves out a schema that is searched anyway.
            let text = format!(
                "SELECT a.attrelid, a.attnum, n.nspname, c.relname, a.attname
                   FROM pg_catalog.pg_attribute a
                   JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
                   JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                  WHERE (a.attrelid, a.attnum) IN ({}) AND NOT a.attisdropped",
                numbers.join(", ")
            );
            for row in self.query(&text).await? {
                let row: Option<Vec<String>> = row.into_iter().collect();
                let Some(Ok([table, number, schema, name, column])) =
                    row.map(<[String; 5]>::try_from)
                else {
                    continue;
                };
                if let (Ok(table), Ok(number)) = (table.parse(), number.parse()) {
                    let source = SourceColumn { schema, table: name, column };
                    found.insert(Origin::Numbered { table, column: number }, source);
                }
            }
        }
        let name = |origin: &Origin| match origin {
            Origin::Named(names) => Some(names.clone()),
            numbers => found.get(numbers).cloned(),
        };
        Ok(origins.iter().map(name).collect())
    }

    /// Any error ends a transaction here, unless there is a savepoint to go back to.
    async fn shield(&mut self) -> Result<(), DbError> {
        if self.in_transaction() {
            self.query("SAVEPOINT raptor_shield").await?;
            self.shielded = true;
        }
        Ok(())
    }

    async fn unshield(&mut self, failed: bool) -> Result<(), DbError> {
        if !std::mem::take(&mut self.shielded) {
            return Ok(());
        }
        let release = "RELEASE SAVEPOINT raptor_shield";
        let back = format!("ROLLBACK TO SAVEPOINT raptor_shield; {release}");
        let text = if failed { &back } else { release };
        if self.query(text).await.is_err() {
            self.wire = None;
            return Err(error::lost());
        }
        Ok(())
    }

    fn in_transaction(&self) -> bool {
        self.settings.in_transaction && self.wire.is_some()
    }

    fn transaction_failed(&self) -> bool {
        self.wire.as_ref().is_some_and(Wire::transaction_failed)
    }

    async fn context(&mut self) -> Result<SessionContext, DbError> {
        let text = "SELECT current_schema(), current_setting('standard_conforming_strings')";
        let rows = match self.query(text).await {
            Ok(rows) => rows,
            // In a transaction that has failed, the server answers nothing.
            Err(error) if error.code.as_deref() == Some("25P02") => {
                let settings = self.server.settings.clone();
                return Ok(SessionContext { current_schema: None, settings });
            }
            Err(error) => return Err(error),
        };
        let mut row = rows.into_iter().next().unwrap_or_default().into_iter();
        let current_schema = row.next().flatten();
        self.server.settings.sql_modes = modes(&row.next().flatten().unwrap_or_default());
        Ok(SessionContext { current_schema, settings: self.server.settings.clone() })
    }

    async fn use_schema(&mut self, schema: &str) -> Result<(), DbError> {
        without_zero(schema)?;
        let mut wire = self.wire.take().ok_or_else(error::lost)?;
        let result = use_schema(&mut wire, schema).await;
        if !result.as_ref().is_err_and(|e| e.kind == ErrorKind::ConnectionLost) {
            self.wire = Some(wire);
        }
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
        let mut wire = self.wire.take().ok_or_else(error::lost)?;
        // Without an answer the network is gone, though nothing says so.
        match crate::timeout(self.control.patience, run::settle(&mut wire)).await {
            Some(Ok(())) => {
                self.wire = Some(wire);
                Ok(())
            }
            _ => Err(error::lost()),
        }
    }

    async fn close(mut self: Box<Self>) {
        if let Some(wire) = self.wire.take() {
            wire.close().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_their_number() {
        assert_eq!(version("90023"), Some(ServerVersion::new(9, 0, 23)));
        assert_eq!(version("90624"), Some(ServerVersion::new(9, 6, 24)));
        assert_eq!(version("100023"), Some(ServerVersion::new(10, 23, 0)));
        assert_eq!(version("180001"), Some(ServerVersion::new(18, 1, 0)));
        assert_eq!(version("new"), None);
    }

    #[test]
    fn literals_mean_the_same_in_every_mode() {
        assert_eq!(quote("it's"), "'it''s'");
        assert_eq!(quote(r"a\'b"), r"E'a\\''b'");
        assert_eq!(quote_name("a\"b"), "\"a\"\"b\"");
    }
}
