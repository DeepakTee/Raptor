//! Reads the schema from `information_schema`, always in bulk: the number of
//! queries does not depend on the number of tables.

use std::collections::{BTreeMap, HashMap};

use mysql_async::{Row, Value};
use raptor_catalog::{
    CatalogDelta, ColumnDef, ExtraDetails, ForeignKeyDef, IndexDef, ObjectDef, ObjectKind,
    ObjectName, ParameterDef, ParameterMode, SchemaChange, SchemaDef, SchemaNames,
};

use super::{session::MySqlSession, system};
use crate::{DbError, IntrospectScope, IntrospectStep, Session, Stage};

pub(super) async fn introspect(
    session: &mut MySqlSession,
    step: IntrospectStep,
    scope: IntrospectScope,
) -> Result<CatalogDelta, DbError> {
    let mut delta = CatalogDelta::default();
    match (step, scope) {
        (IntrospectStep::Names, _) => {
            delta.settings = Some(session.server().settings.clone());
            delta.changes = names(session).await?;
        }
        (IntrospectStep::Structure, IntrospectScope::AllSchemas) => {
            for schema in schemas(session).await? {
                if !system::NAMES.contains(&schema.as_str()) {
                    delta.changes.push(structure(session, schema).await?);
                }
            }
        }
        (IntrospectStep::Structure, IntrospectScope::Schema(schema)) => {
            delta.changes.push(structure(session, schema).await?);
        }
        (IntrospectStep::Structure, IntrospectScope::Object { schema, object }) => {
            delta.changes = one_object(session, schema, object).await?;
        }
        (IntrospectStep::Source, IntrospectScope::Object { schema, object }) => {
            let text = source(session, &schema, &object).await?;
            delta.changes.push(SchemaChange::Source { schema, object, text });
        }
        (IntrospectStep::Source, _) => {
            return Err(DbError::new(Stage::Statement, "Definitions load one object at a time."));
        }
    }
    Ok(delta)
}

/// A result row, read from left to right.
struct Cells(std::vec::IntoIter<Value>);

impl Cells {
    /// The next value. `None` for `NULL`.
    fn maybe(&mut self) -> Option<String> {
        match self.0.next()? {
            Value::Bytes(bytes) => Some(
                String::from_utf8(bytes)
                    .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
            ),
            _ => None,
        }
    }

    fn text(&mut self) -> String {
        self.maybe().unwrap_or_default()
    }

    fn number(&mut self) -> u32 {
        self.text().parse().unwrap_or(0)
    }
}

async fn rows(
    session: &mut MySqlSession,
    query: &str,
) -> Result<impl Iterator<Item = Cells> + use<>, DbError> {
    let rows: Vec<Row> = session.query(query).await?;
    Ok(rows
        .into_iter()
        .map(|row| Cells(row.unwrap_raw().into_iter().flatten().collect::<Vec<_>>().into_iter())))
}

/// A text as a literal. The mode is our own session's, which nothing changes.
fn quote(session: &MySqlSession, text: &str) -> String {
    let text = text.replace('\'', "''");
    if session.server().settings.has_mode("NO_BACKSLASH_ESCAPES") {
        format!("'{text}'")
    } else {
        format!("'{}'", text.replace('\\', "\\\\"))
    }
}

fn quote_name(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

async fn schemas(session: &mut MySqlSession) -> Result<Vec<String>, DbError> {
    let query = "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA";
    Ok(rows(session, query).await?.map(|mut row| row.text()).collect())
}

/// Every visible schema with the names of what it holds.
async fn names(session: &mut MySqlSession) -> Result<Vec<SchemaChange>, DbError> {
    let mut found: BTreeMap<String, Vec<ObjectName>> =
        schemas(session).await?.into_iter().map(|name| (name, Vec::new())).collect();
    let system = "('information_schema', 'mysql', 'performance_schema', 'sys')";
    for query in [
        format!(
            "SELECT TABLE_SCHEMA, TABLE_NAME, IF(TABLE_TYPE = 'VIEW', 'VIEW', 'TABLE')
             FROM information_schema.TABLES WHERE TABLE_SCHEMA NOT IN {system}"
        ),
        format!(
            "SELECT ROUTINE_SCHEMA, ROUTINE_NAME, ROUTINE_TYPE
             FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA NOT IN {system}"
        ),
        format!(
            "SELECT TRIGGER_SCHEMA, TRIGGER_NAME, 'TRIGGER'
             FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA NOT IN {system}"
        ),
    ] {
        for mut row in rows(session, &query).await? {
            let (schema, name, kind) = (row.text(), row.text(), kind(&row.text()));
            // Made since the first query. The next refresh finds it.
            if let Some(objects) = found.get_mut(&schema) {
                objects.push(ObjectName { kind, name });
            }
        }
    }
    let version = session.server().settings.version;
    let mut structures = Vec::new();
    for name in system::NAMES {
        if let Some(objects) = found.get_mut(name)
            && let Some(def) = system::schema(name, version)
        {
            *objects = def.objects.iter().map(ObjectDef::object_name).collect();
            structures.push(SchemaChange::Structure(def));
        }
    }
    let names = found.into_iter().map(|(name, objects)| SchemaNames { name, objects }).collect();
    let mut changes = vec![SchemaChange::Names(names)];
    changes.append(&mut structures);
    Ok(changes)
}

fn kind(text: &str) -> ObjectKind {
    match text {
        "VIEW" => ObjectKind::View,
        "PROCEDURE" => ObjectKind::Procedure,
        "FUNCTION" => ObjectKind::Function,
        "TRIGGER" => ObjectKind::Trigger,
        _ => ObjectKind::Table,
    }
}

/// One schema with everything in it. Any failure discards all of it (CAT-8).
async fn structure(session: &mut MySqlSession, schema: String) -> Result<SchemaChange, DbError> {
    if system::NAMES.contains(&schema.as_str())
        && let Some(def) = system::schema(&schema, session.server().settings.version)
    {
        return Ok(SchemaChange::Structure(def));
    }
    let extra = schema_details(session, &schema).await?;
    let mut objects = tables(session, &schema, None).await?;
    objects.append(&mut routines(session, &schema, None).await?);
    objects.append(&mut triggers(session, &schema, None).await?);
    Ok(SchemaChange::Structure(SchemaDef { name: schema, objects, extra, ..SchemaDef::default() }))
}

async fn one_object(
    session: &mut MySqlSession,
    schema: String,
    object: ObjectName,
) -> Result<Vec<SchemaChange>, DbError> {
    let name = Some(object.name.as_str());
    let found = match object.kind {
        ObjectKind::Table | ObjectKind::View => tables(session, &schema, name).await?,
        ObjectKind::Procedure | ObjectKind::Function => routines(session, &schema, name).await?,
        ObjectKind::Trigger => triggers(session, &schema, name).await?,
    };
    // A procedure and a function may share a name; a table may now be a view.
    let mut changes = Vec::new();
    if !found.iter().any(|o| o.object_name() == object) {
        changes
            .push(SchemaChange::ObjectRemoved { schema: schema.clone(), object: object.clone() });
    }
    let same_group = |o: &ObjectDef| o.kind == object.kind || o.kind.is_relation();
    changes.extend(
        found
            .into_iter()
            .filter(same_group)
            .map(|object| SchemaChange::Object { schema: schema.clone(), object }),
    );
    Ok(changes)
}

async fn schema_details(session: &mut MySqlSession, schema: &str) -> Result<ExtraDetails, DbError> {
    let query = format!(
        "SELECT DEFAULT_CHARACTER_SET_NAME, DEFAULT_COLLATION_NAME
         FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = {}",
        quote(session, schema)
    );
    let mut extra = ExtraDetails::new();
    for mut row in rows(session, &query).await? {
        extra.insert("Character set".into(), row.text());
        extra.insert("Collation".into(), row.text());
    }
    Ok(extra)
}

/// Tables and views, or only one of them.
async fn tables(
    session: &mut MySqlSession,
    schema: &str,
    only: Option<&str>,
) -> Result<Vec<ObjectDef>, DbError> {
    let mut filter = format!("TABLE_SCHEMA = {}", quote(session, schema));
    if let Some(name) = only {
        filter += &format!(" AND TABLE_NAME = {}", quote(session, name));
    }
    let mut objects = Vec::new();
    let mut positions = HashMap::new();
    let query = format!(
        "SELECT TABLE_NAME, TABLE_TYPE, TABLE_COMMENT, ENGINE, TABLE_COLLATION
         FROM information_schema.TABLES WHERE {filter}"
    );
    for mut row in rows(session, &query).await? {
        let (name, view) = (row.text(), row.text() == "VIEW");
        let kind = if view { ObjectKind::View } else { ObjectKind::Table };
        let mut object = ObjectDef::new(kind, name.clone());
        let comment = row.text();
        // A view's comment is only ever a remark by the server.
        if !view {
            object.comment = comment;
            for title in ["Engine", "Collation"] {
                if let Some(value) = row.maybe() {
                    object.extra.insert(title.into(), value);
                }
            }
        }
        positions.insert(name, objects.len());
        objects.push(object);
    }

    let query = format!(
        "SELECT TABLE_NAME, ORDINAL_POSITION, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT,
           COLUMN_COMMENT, EXTRA, GENERATION_EXPRESSION
         FROM information_schema.COLUMNS WHERE {filter}"
    );
    let mut columns: Vec<_> = rows(session, &query)
        .await?
        .filter_map(|mut row| {
            let table = *positions.get(&row.text())?;
            let position = row.number();
            let (name, type_name) = (row.text(), row.text());
            let mut column = ColumnDef {
                name,
                allowed_values: enum_values(&type_name),
                type_name,
                nullable: row.text() == "YES",
                default: row.maybe(),
                comment: row.text(),
                extra: ExtraDetails::new(),
            };
            // `DEFAULT_GENERATED` only says that the default is an expression.
            let attributes = row.text().replace("DEFAULT_GENERATED", "");
            if !attributes.trim().is_empty() {
                column.extra.insert("Attributes".into(), attributes.trim().to_lowercase());
            }
            let expression = row.text();
            if !expression.is_empty() {
                column.extra.insert("Generated as".into(), expression);
            }
            Some((table, position, column))
        })
        .collect();
    columns.sort_by_key(|(table, position, _)| (*table, *position));
    for (table, _, column) in columns {
        objects[table].columns.push(column);
    }

    let query = format!(
        "SELECT TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX, NON_UNIQUE, COLUMN_NAME
         FROM information_schema.STATISTICS WHERE {filter}"
    );
    let mut parts: Vec<_> = rows(session, &query)
        .await?
        .filter_map(|mut row| {
            let table = *positions.get(&row.text())?;
            Some((table, row.text(), row.number(), row.text() == "0", row.maybe()))
        })
        .collect();
    parts.sort();
    for (table, name, _, unique, column) in parts {
        let indexes = &mut objects[table].indexes;
        if indexes.last().is_none_or(|index: &IndexDef| index.name != name) {
            let primary = name == "PRIMARY";
            indexes.push(IndexDef { name, primary, unique, columns: Vec::new() });
        }
        // An index on an expression has no column there.
        if let Some(index) = indexes.last_mut() {
            index.columns.extend(column);
        }
    }

    let query = format!(
        "SELECT TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION, COLUMN_NAME,
           REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME
         FROM information_schema.KEY_COLUMN_USAGE
         WHERE {filter} AND REFERENCED_TABLE_NAME IS NOT NULL"
    );
    let mut parts: Vec<_> = rows(session, &query)
        .await?
        .filter_map(|mut row| {
            let table = *positions.get(&row.text())?;
            Some((
                table,
                row.text(),
                row.number(),
                [row.text(), row.text(), row.text(), row.text()],
            ))
        })
        .collect();
    parts.sort();
    for (table, name, _, [column, schema, referenced, to]) in parts {
        let keys = &mut objects[table].foreign_keys;
        if keys.last().is_none_or(|key: &ForeignKeyDef| key.name != name) {
            keys.push(ForeignKeyDef {
                name,
                referenced_schema: schema,
                referenced_table: referenced,
                ..ForeignKeyDef::default()
            });
        }
        if let Some(key) = keys.last_mut() {
            key.columns.push(column);
            key.referenced_columns.push(to);
        }
    }
    Ok(objects)
}

/// Procedures and functions, or only those with one name.
async fn routines(
    session: &mut MySqlSession,
    schema: &str,
    only: Option<&str>,
) -> Result<Vec<ObjectDef>, DbError> {
    let schema = quote(session, schema);
    let only = only.map(|name| quote(session, name));
    let and = |column: &str| {
        only.as_ref().map(|name| format!(" AND {column} = {name}")).unwrap_or_default()
    };
    let query = format!(
        "SELECT ROUTINE_TYPE, ROUTINE_NAME, ROUTINE_COMMENT, IS_DETERMINISTIC, SQL_DATA_ACCESS
         FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = {schema}{}",
        and("ROUTINE_NAME")
    );
    let mut objects = BTreeMap::new();
    for mut row in rows(session, &query).await? {
        let kind = kind(&row.text());
        let mut object = ObjectDef::new(kind, row.text());
        object.comment = row.text();
        object.extra.insert("Deterministic".into(), row.text().to_lowercase());
        object.extra.insert("Data access".into(), row.text().to_lowercase());
        objects.insert(object.object_name(), object);
    }
    let query = format!(
        "SELECT ROUTINE_TYPE, SPECIFIC_NAME, ORDINAL_POSITION, PARAMETER_MODE, PARAMETER_NAME,
           DTD_IDENTIFIER
         FROM information_schema.PARAMETERS WHERE SPECIFIC_SCHEMA = {schema}{}",
        and("SPECIFIC_NAME")
    );
    let mut parameters: Vec<_> = rows(session, &query)
        .await?
        .map(|mut row| {
            let kind = kind(&row.text());
            let of = ObjectName { kind, name: row.text() };
            (of, row.number(), row.text(), row.text(), row.text())
        })
        .collect();
    parameters.sort();
    for (of, position, mode, name, type_name) in parameters {
        let Some(object) = objects.get_mut(&of) else { continue };
        // Number 0 is what a function returns.
        if position == 0 {
            object.returns = Some(type_name);
            continue;
        }
        let mode = match mode.as_str() {
            "OUT" => ParameterMode::Out,
            "INOUT" => ParameterMode::InOut,
            _ => ParameterMode::In,
        };
        object.parameters.push(ParameterDef { name, type_name, mode });
    }
    Ok(objects.into_values().collect())
}

async fn triggers(
    session: &mut MySqlSession,
    schema: &str,
    only: Option<&str>,
) -> Result<Vec<ObjectDef>, DbError> {
    let mut filter = format!("TRIGGER_SCHEMA = {}", quote(session, schema));
    if let Some(name) = only {
        filter += &format!(" AND TRIGGER_NAME = {}", quote(session, name));
    }
    let query = format!(
        "SELECT TRIGGER_NAME, EVENT_OBJECT_TABLE, ACTION_TIMING, EVENT_MANIPULATION
         FROM information_schema.TRIGGERS WHERE {filter}"
    );
    let found = rows(session, &query).await?.map(|mut row| {
        let mut object = ObjectDef::new(ObjectKind::Trigger, row.text());
        object.parent = Some(row.text());
        let when = format!("{} {}", row.text(), row.text()).to_lowercase();
        object.extra.insert("Runs".into(), when);
        object
    });
    Ok(found.collect())
}

/// The statement that creates an object.
async fn source(
    session: &mut MySqlSession,
    schema: &str,
    object: &ObjectName,
) -> Result<String, DbError> {
    let (kind, column) = match object.kind {
        ObjectKind::Table => ("TABLE", 1),
        ObjectKind::View => ("VIEW", 1),
        ObjectKind::Procedure => ("PROCEDURE", 2),
        ObjectKind::Function => ("FUNCTION", 2),
        ObjectKind::Trigger => ("TRIGGER", 2),
    };
    let query = format!("SHOW CREATE {kind} {}.{}", quote_name(schema), quote_name(&object.name));
    let row = rows(session, &query).await?.next();
    row.and_then(|mut row| row.0.nth(column).and_then(|v| Cells(vec![v].into_iter()).maybe()))
        // The server leaves out the text if the user may not see it.
        .ok_or_else(|| {
            DbError::new(Stage::Statement, "This user may not read the object's definition.")
        })
}

/// The values of an `enum(...)` type, as the server writes it.
pub(super) fn enum_values(type_name: &str) -> Vec<String> {
    let Some(list) = type_name.strip_prefix("enum(").and_then(|t| t.strip_suffix(')')) else {
        return Vec::new();
    };
    let mut values = Vec::new();
    let mut value: Option<String> = None;
    let mut letters = list.chars().peekable();
    while let Some(letter) = letters.next() {
        match (&mut value, letter) {
            (None, '\'') => value = Some(String::new()),
            (None, _) => {}
            (Some(text), '\'') => {
                if letters.next_if_eq(&'\'').is_some() {
                    text.push('\'');
                } else {
                    values.extend(value.take());
                }
            }
            (Some(text), '\\') => match letters.next() {
                Some('n') => text.push('\n'),
                Some('r') => text.push('\r'),
                Some('0') => text.push('\0'),
                Some(other) => text.push(other),
                None => {}
            },
            (Some(text), other) => text.push(other),
        }
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_values_are_read_as_the_server_writes_them() {
        for (text, expected) in [
            ("enum('new','paid')", vec!["new", "paid"]),
            (r"enum('it''s','a,b','back\\slash','')", vec!["it's", "a,b", r"back\slash", ""]),
            (r"enum('two\nlines')", vec!["two\nlines"]),
            ("varchar(10)", vec![]),
            ("enum('broken", vec![]),
        ] {
            assert_eq!(enum_values(text), expected, "{text}");
        }
    }
}
