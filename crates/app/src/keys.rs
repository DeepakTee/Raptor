//! Following a foreign key from a cell of a result (NAV-1 to NAV-3): which keys
//! there are, and the query that reads what they lead to.
//!
//! Any doubt about where a value comes from ends it with a reason. Rows that do not
//! belong to the value would look as if they did.

use std::{fmt, sync::Arc};

use raptor_catalog::{CatalogSnapshot, ForeignKeyView, LoadStage, ObjectKind, ObjectView};
use raptor_db::{Origin, Session, SourceColumn, ValueKind};
use raptor_sql::{Language, RowSource};
use raptor_store::Profile;
use serde::{Deserialize, Serialize};

use crate::{CellValue, EventKind, JobId, ServiceError, StoredResult, core::Core, jobs::Stop};

/// Which way to follow a foreign key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyWay {
    /// To the row that a value points to.
    Referenced,
    /// To the rows that point to the row of a value.
    Referencing,
}

/// Names a foreign key.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyName {
    /// The schema of the table that declares it.
    pub schema: String,
    /// That table.
    pub table: String,
    /// The name of the constraint.
    pub name: String,
}

/// A foreign key that can be followed from a cell.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyOffer {
    /// The key.
    pub key: KeyName,
    /// The schema and name of the table that it leads to.
    pub table: (String, String),
    /// The columns that are compared there.
    pub columns: Vec<String>,
}

impl fmt::Debug for KeyName {
    /// Leaves out the names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeyName")
    }
}

impl fmt::Debug for KeyOffer {
    /// Leaves out the names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeyOffer")
    }
}

/// Why no key can be followed from a cell.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NoKey {
    /// The value comes from no column, or the server does not say from which.
    NoColumn,
    /// The column belongs to a view.
    View,
    /// The server names a column, but that is not certain to be the right one.
    Uncertain,
    /// The table is not in the schema that was read.
    UnknownTable,
    /// The structure of a schema could not be read.
    NotLoaded,
    /// The column is in no foreign key.
    NotReferenced,
    /// No table points to this one.
    NotReferencing,
    /// The value, or another one of the key, is `NULL`.
    Null,
    /// The key has more columns, and these are not in the result.
    Missing(Vec<String>),
    /// The key needs several columns, and the query reads the table more than once.
    SeveralRows,
    /// A value cannot be written so that it means exactly the same.
    Inexact,
    /// The tab, or its profile, uses another server by now.
    OtherConnection,
    /// The session that has read the result held something that a new one lacks.
    OtherSession,
}

impl fmt::Debug for NoKey {
    /// Leaves out the names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoColumn => "NoColumn",
            Self::View => "View",
            Self::Uncertain => "Uncertain",
            Self::UnknownTable => "UnknownTable",
            Self::NotLoaded => "NotLoaded",
            Self::NotReferenced => "NotReferenced",
            Self::NotReferencing => "NotReferencing",
            Self::Null => "Null",
            Self::Missing(_) => "Missing",
            Self::SeveralRows => "SeveralRows",
            Self::Inexact => "Inexact",
            Self::OtherConnection => "OtherConnection",
            Self::OtherSession => "OtherSession",
        })
    }
}

impl fmt::Display for NoKey {
    /// For the user, never for a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoColumn => "This value does not come straight from the column of a table.",
            Self::View => "This column belongs to a view, and views have no foreign keys.",
            Self::Uncertain => {
                "It is not certain which column this value comes from. Select it straight from its \
                 table, without a subquery, a WITH or a temporary table."
            }
            Self::UnknownTable => {
                "The table is not in the schema that was read. Refresh the schema and try again."
            }
            Self::NotLoaded => "The structure of the schema could not be read.",
            Self::NotReferenced => "This column is in no foreign key.",
            Self::NotReferencing => "No foreign key points to this table.",
            Self::Null => "The value is NULL, so it points to no row, and no row points to it.",
            Self::Missing(columns) => {
                return write!(
                    f,
                    "The key also needs {}. Add what is missing to the query.",
                    columns.join(", ")
                );
            }
            Self::SeveralRows => {
                "The key has several columns, and the query may take them from different rows, \
                 because it reads the table more than once."
            }
            Self::Inexact => "This value cannot be compared exactly.",
            Self::OtherConnection => "This result is from another connection than the tab has now.",
            Self::OtherSession => {
                "The session that has read this result is over, and it held something that the new \
                 one lacks. Run the query again."
            }
        })
    }
}

impl From<NoKey> for ServiceError {
    fn from(why: NoKey) -> Self {
        Self::NoKey(why)
    }
}

/// What `Command::FollowKey` asks for.
pub(crate) struct Follow {
    pub result: Arc<StoredResult>,
    /// As the server sent it.
    pub row: u64,
    pub column: usize,
    pub way: KeyWay,
    pub key: Option<KeyName>,
}

/// What there is to do.
pub(crate) enum Found {
    /// This key, and the query for it.
    One(String),
    /// The user has to choose.
    Several(Vec<KeyOffer>),
}

/// Whether two profiles lead to the same server, as the same user.
pub(crate) fn same_place(a: &Profile, b: &Profile) -> bool {
    let place = |p: &Profile| {
        (
            p.engine.clone(),
            p.host.clone(),
            p.port,
            p.user.clone(),
            p.database.clone(),
            p.ssh.clone(),
        )
    };
    place(a) == place(b)
}

/// A key, and which column of the result holds each of its values.
struct Path<'a> {
    offer: KeyOffer,
    key: ForeignKeyView<'a>,
    values: Vec<usize>,
}

impl Follow {
    /// Finds the keys. `session` is that of the tab, and reads no table.
    pub async fn find(
        &self,
        core: &Arc<Core>,
        job: JobId,
        stop: &Stop,
        session: &mut dyn Session,
        language: &dyn Language,
    ) -> Result<Found, ServiceError> {
        let (result, made) = (&self.result, &self.result.made);
        let metas = result.columns();
        let cell = metas.get(self.column).ok_or(ServiceError::NotFound)?;
        let value = result.value(self.row, self.column).ok_or(ServiceError::NotFound)?;
        let origin = cell.origin.as_ref().ok_or(NoKey::NoColumn)?;
        if value == CellValue::Null {
            return Err(NoKey::Null.into());
        }
        // The columns of the result that may be from the same row of that table.
        let beside: Vec<usize> = (0..metas.len())
            .filter(|ix| {
                metas[*ix].table == cell.table
                    && metas[*ix].origin.as_ref().is_some_and(|o| same_table(o, origin))
            })
            .collect();
        let origins: Vec<_> = beside.iter().filter_map(|ix| metas[*ix].origin.clone()).collect();
        let sources = session.origins(&origins).await.map_err(ServiceError::Database)?;
        let sources: Vec<_> = beside.into_iter().zip(sources).collect();
        let source = sources.iter().find(|(ix, _)| *ix == self.column).and_then(|(_, s)| s.clone());
        let source = source.ok_or(NoKey::Uncertain)?;
        let rows = made.language.row_source(&made.statement, &source.table, cell.table.as_deref());
        if rows == RowSource::Unknown {
            return Err(NoKey::Uncertain.into());
        }
        self.load(core, job, stop, &source).await?;
        let catalog = core.catalog(&made.profile).ok_or(NoKey::NotLoaded)?;
        let paths = self.paths(&catalog, &source, &sources, rows)?;
        let chosen = match &self.key {
            Some(key) => paths.iter().find(|path| path.offer.key == *key),
            None if paths.len() == 1 => paths.first(),
            None => return Ok(Found::Several(paths.into_iter().map(|p| p.offer).collect())),
        };
        let path = chosen.ok_or(ServiceError::NotFound)?;
        // A temporary table may hide the one that the key means.
        let (schema, table) = path.offer.table.clone();
        let column = path.offer.columns.first().cloned().unwrap_or_default();
        let target = Origin::Named(SourceColumn { schema, table, column });
        let there = session.origins(&[target]).await.map_err(ServiceError::Database)?;
        if there.iter().any(Option::is_none) {
            return Err(NoKey::Uncertain.into());
        }
        Ok(Found::One(self.query(path, language)?))
    }

    /// Reads the structure of the schemas that matter, if that is still to come.
    async fn load(
        &self,
        core: &Arc<Core>,
        job: JobId,
        stop: &Stop,
        source: &SourceColumn,
    ) -> Result<(), ServiceError> {
        let profile = &self.result.made.profile;
        let missing = |core: &Core| -> Vec<String> {
            let Some(catalog) = core.catalog(profile) else { return vec![source.schema.clone()] };
            if catalog.schema(&source.schema).is_none() {
                return vec![source.schema.clone()];
            }
            let schemas = catalog.schemas().filter(|schema| {
                // A key into this table can be declared in any schema.
                let matters = self.way == KeyWay::Referencing || schema.name() == source.schema;
                matters && schema.stage() != LoadStage::Structure
            });
            schemas.map(|schema| schema.name().to_owned()).collect()
        };
        let mut before = Vec::new();
        loop {
            let schemas = missing(core);
            if schemas.is_empty() {
                return Ok(());
            }
            // The first time may only tell which schemas there are.
            if schemas == before {
                return Err(NoKey::NotLoaded.into());
            }
            before.clone_from(&schemas);
            core.jobs.emit(job, EventKind::ReadingStructure { schemas: schemas.len() });
            core.read_structure(job, profile, schemas, stop).await?;
        }
    }

    /// The keys that can be followed. Fails if there is none.
    fn paths<'a>(
        &self,
        catalog: &'a CatalogSnapshot,
        source: &SourceColumn,
        sources: &[(usize, Option<SourceColumn>)],
        rows: RowSource,
    ) -> Result<Vec<Path<'a>>, NoKey> {
        let table = catalog.schema(&source.schema).and_then(|s| s.relation(&source.table));
        let table: ObjectView<'a> = table.ok_or(NoKey::UnknownTable)?;
        if table.kind() == ObjectKind::View {
            return Err(NoKey::View);
        }
        let column = |s: &SourceColumn| {
            Some(catalog.column(&s.schema, &s.table, &s.column)?.name().to_owned())
        };
        let own = column(source).ok_or(NoKey::UnknownTable)?;
        // Which columns of the table the result has. That of the cell comes first.
        let mut here = vec![(own.clone(), self.column)];
        here.extend(sources.iter().filter_map(|(ix, s)| Some((column(s.as_ref()?)?, *ix))));
        let keys: Vec<_> = match self.way {
            KeyWay::Referenced => {
                let with = |key: &ForeignKeyView<'_>| key.column_pairs().any(|(c, _)| c == own);
                table.foreign_keys().filter(with).collect()
            }
            KeyWay::Referencing => table.referenced_by().collect(),
        };
        let mut why = match self.way {
            KeyWay::Referenced => NoKey::NotReferenced,
            KeyWay::Referencing => NoKey::NotReferencing,
        };
        let mut paths = Vec::new();
        for key in keys {
            match self.path(key, &here, rows) {
                Ok(path) => paths.push(path),
                Err(reason) => why = reason,
            }
        }
        if paths.is_empty() { Err(why) } else { Ok(paths) }
    }

    fn path<'a>(
        &self,
        key: ForeignKeyView<'a>,
        here: &[(String, usize)],
        rows: RowSource,
    ) -> Result<Path<'a>, NoKey> {
        let declares = key.table();
        let (target_schema, target) = key.target_name();
        let there = match self.way {
            KeyWay::Referenced => (target_schema, target),
            KeyWay::Referencing => (declares.schema().name(), declares.name()),
        };
        let (mut values, mut columns, mut missing) = (Vec::new(), Vec::new(), Vec::new());
        for (own, referenced) in key.column_pairs() {
            let (mine, other) = match self.way {
                KeyWay::Referenced => (own, referenced),
                KeyWay::Referencing => (referenced, own),
            };
            columns.push(other.to_owned());
            // MySQL may write a name differently in a key and in its table.
            let same = |name: &str| name == mine || name.to_lowercase() == mine.to_lowercase();
            let exact = here.iter().find(|(name, _)| name == mine);
            match exact.or_else(|| here.iter().find(|(name, _)| same(name))) {
                Some((_, ix)) => values.push(*ix),
                None => missing.push(mine.to_owned()),
            }
        }
        if !missing.is_empty() || values.is_empty() {
            return Err(NoKey::Missing(missing));
        }
        // The value of the cell itself is certain. Others have to be from its row.
        if rows != RowSource::One && values.iter().any(|ix| *ix != self.column) {
            return Err(NoKey::SeveralRows);
        }
        if values.iter().any(|ix| self.result.value(self.row, *ix) == Some(CellValue::Null)) {
            return Err(NoKey::Null);
        }
        let key_name = KeyName {
            schema: declares.schema().name().into(),
            table: declares.name().into(),
            name: key.name().into(),
        };
        let table = (there.0.to_owned(), there.1.to_owned());
        Ok(Path { offer: KeyOffer { key: key_name, table, columns }, key, values })
    }

    /// The query for the rows that a key leads to.
    fn query(&self, path: &Path<'_>, language: &dyn Language) -> Result<String, ServiceError> {
        debug_assert_eq!(path.key.column_pairs().len(), path.values.len());
        let (schema, table) = &path.offer.table;
        let mut text = format!(
            "SELECT * FROM {}.{} WHERE ",
            language.quote_name(schema),
            language.quote_name(table)
        );
        for (at, (column, ix)) in path.offer.columns.iter().zip(&path.values).enumerate() {
            if at > 0 {
                text.push_str(" AND ");
            }
            let value = self.result.value(self.row, *ix).ok_or(ServiceError::NotFound)?;
            let value = literal(&value, self.result.columns()[*ix].kind, language)?;
            text.push_str(&format!("{} = {value}", language.quote_name(column)));
        }
        Ok(text)
    }
}

/// Whether two origins are in one table.
fn same_table(a: &Origin, b: &Origin) -> bool {
    match (a, b) {
        (Origin::Named(a), Origin::Named(b)) => (&a.schema, &a.table) == (&b.schema, &b.table),
        (Origin::Numbered { table: a, .. }, Origin::Numbered { table: b, .. }) => a == b,
        _ => false,
    }
}

/// A value as a literal that is equal to it.
fn literal(value: &CellValue, kind: ValueKind, language: &dyn Language) -> Result<String, NoKey> {
    match (value, kind) {
        (CellValue::Null, _) => Err(NoKey::Null),
        // What the server shows of these is not all that it compares.
        (_, ValueKind::Float | ValueKind::Json) => Err(NoKey::Inexact),
        (CellValue::Text(text), ValueKind::Integer | ValueKind::Decimal) if is_number(text) => {
            Ok(text.clone())
        }
        (CellValue::Text(text), _) => Ok(language.quote_text(text)),
        (CellValue::Binary(bytes), ValueKind::Binary) => Ok(language.quote_bytes(bytes)),
        // It should be text, and is not.
        (CellValue::Binary(_), _) => Err(NoKey::Inexact),
    }
}

/// Digits, with a sign and a point at most.
fn is_number(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, part) = digits.split_once('.').unwrap_or((digits, "0"));
    let all = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    all(whole) && all(part)
}

#[cfg(test)]
mod tests {
    use raptor_sql::{mysql::MySql, postgres::Postgres};

    use super::*;

    #[test]
    fn literals_mean_exactly_the_value() {
        let (mysql, postgres) = (MySql::default(), Postgres::default());
        let text = |text: &str| CellValue::Text(text.into());
        for (value, kind, in_mysql, in_postgres) in [
            (
                text("18446744073709551615"),
                ValueKind::Integer,
                "18446744073709551615",
                "18446744073709551615",
            ),
            (text("-0.10"), ValueKind::Decimal, "-0.10", "-0.10"),
            (text("NaN"), ValueKind::Decimal, "'NaN'", "'NaN'"),
            (text("1 OR 1"), ValueKind::Integer, "'1 OR 1'", "'1 OR 1'"),
            (text("it's \\ ?"), ValueKind::Text, "'it''s \\\\ ?'", "E'it''s \\\\ ?'"),
            (text("2026-01-02"), ValueKind::Temporal, "'2026-01-02'", "'2026-01-02'"),
            (CellValue::Binary(vec![0, 255]), ValueKind::Binary, "X'00FF'", "E'\\\\x00ff'::bytea"),
        ] {
            assert_eq!(literal(&value, kind, &mysql).as_deref(), Ok(in_mysql));
            assert_eq!(literal(&value, kind, &postgres).as_deref(), Ok(in_postgres));
        }
        for (value, kind, why) in [
            (CellValue::Null, ValueKind::Text, NoKey::Null),
            (text("0.1"), ValueKind::Float, NoKey::Inexact),
            (CellValue::Binary(vec![255]), ValueKind::Text, NoKey::Inexact),
        ] {
            assert_eq!(literal(&value, kind, &mysql), Err(why));
        }
    }
}
