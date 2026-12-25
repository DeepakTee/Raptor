//! Reads the schema from `pg_catalog`, always in bulk: the number of queries
//! does not depend on the number of tables. Works on every server since 9.0.

use std::collections::{BTreeMap, HashMap};

use raptor_catalog::{
    CatalogDelta, ColumnDef, ExtraDetails, ForeignKeyDef, IndexDef, ObjectDef, ObjectKind,
    ObjectName, ParameterDef, ParameterMode, SchemaChange, SchemaDef, SchemaNames, ServerVersion,
};

use super::session::{PostgresSession, Row, quote, quote_name};
use crate::{DbError, IntrospectScope, IntrospectStep, Session, Stage};

/// Schemas that hold only the server's own temporary things.
const NOT_HIDDEN: &str = "n.nspname !~ '^pg_(toast|temp)'";
/// Tables, partitioned tables and foreign tables, then views of both kinds.
const RELATIONS: &str = "c.relkind IN ('r', 'p', 'f', 'v', 'm')";
/// Functions that no query can call.
const NOT_INTERNAL: &str = "NOT (n.nspname = 'pg_catalog' AND ('internal'::regtype = ANY \
                            (p.proargtypes) OR p.prorettype IN ('internal'::regtype, \
                            'cstring'::regtype)))";

pub(super) async fn introspect(
    session: &mut PostgresSession,
    step: IntrospectStep,
    scope: IntrospectScope,
) -> Result<CatalogDelta, DbError> {
    let mut delta = CatalogDelta::default();
    match (step, scope) {
        (IntrospectStep::Names, _) => {
            delta.settings = Some(session.server().settings.clone());
            delta.changes = vec![names(session).await?];
        }
        (IntrospectStep::Structure, IntrospectScope::AllSchemas) => {
            let query = format!("SELECT n.nspname FROM pg_namespace n WHERE {NOT_HIDDEN}");
            for mut row in rows(session, &query).await? {
                delta.changes.push(structure(session, row.text()).await?);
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
struct Cells(std::vec::IntoIter<Option<String>>);

impl Cells {
    /// The next value. `None` for `NULL`.
    fn maybe(&mut self) -> Option<String> {
        self.0.next().flatten()
    }

    fn text(&mut self) -> String {
        self.maybe().unwrap_or_default()
    }

    fn number(&mut self) -> u32 {
        self.text().parse().unwrap_or(0)
    }

    fn yes(&mut self) -> bool {
        self.text() == "t"
    }
}

async fn rows(
    session: &mut PostgresSession,
    query: &str,
) -> Result<impl Iterator<Item = Cells> + use<>, DbError> {
    let rows: Vec<Row> = session.query(query).await?;
    Ok(rows.into_iter().map(|row| Cells(row.into_iter())))
}

fn version(session: &PostgresSession) -> ServerVersion {
    session.server().settings.version
}

fn since(session: &PostgresSession, major: u16, minor: u16) -> bool {
    version(session) >= ServerVersion::new(major, minor, 0)
}

/// Whether `p` is a procedure, which exist since version 11.
fn is_procedure(session: &PostgresSession) -> &'static str {
    if since(session, 11, 0) { "p.prokind = 'p'" } else { "false" }
}

fn relation_kind(letter: &str) -> ObjectKind {
    if matches!(letter, "v" | "m") { ObjectKind::View } else { ObjectKind::Table }
}

fn routine_kind(procedure: bool) -> ObjectKind {
    if procedure { ObjectKind::Procedure } else { ObjectKind::Function }
}

/// Every visible schema with the names of what it holds.
async fn names(session: &mut PostgresSession) -> Result<SchemaChange, DbError> {
    let query = format!("SELECT n.nspname FROM pg_namespace n WHERE {NOT_HIDDEN}");
    let mut found: BTreeMap<String, Vec<ObjectName>> =
        rows(session, &query).await?.map(|mut row| (row.text(), Vec::new())).collect();
    let query = format!(
        "SELECT n.nspname, c.relname, c.relkind FROM pg_class c
         JOIN pg_namespace n ON n.oid = c.relnamespace WHERE {RELATIONS} AND {NOT_HIDDEN}"
    );
    for mut row in rows(session, &query).await? {
        let (schema, name, kind) = (row.text(), row.text(), relation_kind(&row.text()));
        // Made since the first query. The next refresh finds it.
        if let Some(objects) = found.get_mut(&schema) {
            objects.push(ObjectName::new(kind, name));
        }
    }
    let query = format!(
        "SELECT n.nspname, p.proname, pg_get_function_identity_arguments(p.oid), {}
         FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
         WHERE {NOT_HIDDEN} AND {NOT_INTERNAL}",
        is_procedure(session)
    );
    for mut row in rows(session, &query).await? {
        let (schema, name, variant) = (row.text(), row.text(), row.text());
        let kind = routine_kind(row.yes());
        if let Some(objects) = found.get_mut(&schema) {
            objects.push(ObjectName { kind, name, variant });
        }
    }
    let query = format!(
        "SELECT n.nspname, t.tgname, c.relname FROM pg_trigger t
         JOIN pg_class c ON c.oid = t.tgrelid JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE NOT t.tgisinternal AND {NOT_HIDDEN}"
    );
    for mut row in rows(session, &query).await? {
        let (schema, name, variant) = (row.text(), row.text(), row.text());
        if let Some(objects) = found.get_mut(&schema) {
            objects.push(ObjectName { kind: ObjectKind::Trigger, name, variant });
        }
    }
    let names = found.into_iter().map(|(name, objects)| SchemaNames { name, objects });
    Ok(SchemaChange::Names(names.collect()))
}

/// One schema with everything in it. Any failure discards all of it (CAT-8).
async fn structure(session: &mut PostgresSession, schema: String) -> Result<SchemaChange, DbError> {
    let mut objects = tables(session, &schema, None).await?;
    objects.append(&mut routines(session, &schema, None).await?);
    objects.append(&mut triggers(session, &schema, None).await?);
    let mut extra = ExtraDetails::new();
    let query = format!(
        "SELECT pg_get_userbyid(n.nspowner), obj_description(n.oid, 'pg_namespace')
         FROM pg_namespace n WHERE n.nspname = {}",
        quote(&schema)
    );
    for mut row in rows(session, &query).await? {
        extra.insert("Owner".into(), row.text());
        if let Some(comment) = row.maybe() {
            extra.insert("Comment".into(), comment);
        }
    }
    Ok(SchemaChange::Structure(SchemaDef { name: schema, objects, extra, ..SchemaDef::default() }))
}

async fn one_object(
    session: &mut PostgresSession,
    schema: String,
    object: ObjectName,
) -> Result<Vec<SchemaChange>, DbError> {
    let name = Some(object.name.as_str());
    let found = match object.kind {
        ObjectKind::Table | ObjectKind::View => tables(session, &schema, name).await?,
        ObjectKind::Procedure | ObjectKind::Function => routines(session, &schema, name).await?,
        ObjectKind::Trigger => triggers(session, &schema, name).await?,
    };
    let mut changes = Vec::new();
    if !found.iter().any(|o| o.object_name() == object) {
        changes.push(SchemaChange::ObjectRemoved { schema: schema.clone(), object });
    }
    let add = |object| SchemaChange::Object { schema: schema.clone(), object };
    changes.extend(found.into_iter().map(add));
    Ok(changes)
}

/// Tables and views, or only one of them.
async fn tables(
    session: &mut PostgresSession,
    schema: &str,
    only: Option<&str>,
) -> Result<Vec<ObjectDef>, DbError> {
    let mut filter = format!("{RELATIONS} AND n.nspname = {}", quote(schema));
    if let Some(name) = only {
        filter += &format!(" AND c.relname = {}", quote(name));
    }
    let from = "pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace";
    let mut objects = Vec::new();
    let mut positions = HashMap::new();
    let query = format!(
        "SELECT c.oid, c.relname, c.relkind, obj_description(c.oid, 'pg_class'),
           pg_get_userbyid(c.relowner) FROM {from} WHERE {filter}"
    );
    for mut row in rows(session, &query).await? {
        let (id, name, letter) = (row.number(), row.text(), row.text());
        let mut object = ObjectDef::new(relation_kind(&letter), name);
        object.comment = row.text();
        object.extra.insert("Owner".into(), row.text());
        let special = match &*letter {
            "p" => Some("partitioned table"),
            "f" => Some("foreign table"),
            "m" => Some("materialized view"),
            _ => None,
        };
        if let Some(special) = special {
            object.extra.insert("Type".into(), special.into());
        }
        positions.insert(id, objects.len());
        objects.push(object);
    }

    // The allowed values of enumerated types. Their order has a column since 9.1.
    let order = if since(session, 9, 1) { "e.enumsortorder" } else { "e.oid" };
    let query = format!("SELECT e.enumtypid, e.enumlabel FROM pg_enum e ORDER BY 1, {order}");
    let mut values: HashMap<u32, Vec<String>> = HashMap::new();
    for mut row in rows(session, &query).await? {
        values.entry(row.number()).or_default().push(row.text());
    }

    let identity = if since(session, 10, 0) { "a.attidentity" } else { "''" };
    let generated = if since(session, 12, 0) { "a.attgenerated" } else { "''" };
    let query = format!(
        "SELECT a.attrelid, a.attname, a.atttypid, format_type(a.atttypid, a.atttypmod),
           a.attnotnull, pg_get_expr(d.adbin, d.adrelid), col_description(a.attrelid, a.attnum),
           {identity}, {generated}
         FROM {from} JOIN pg_attribute a ON a.attrelid = c.oid
         LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
         WHERE {filter} AND a.attnum > 0 AND NOT a.attisdropped
         ORDER BY a.attrelid, a.attnum"
    );
    for mut row in rows(session, &query).await? {
        let Some(&table) = positions.get(&row.number()) else { continue };
        let (name, type_id, type_name) = (row.text(), row.number(), row.text());
        let mut column = ColumnDef {
            name,
            type_name,
            nullable: !row.yes(),
            allowed_values: values.get(&type_id).cloned().unwrap_or_default(),
            default: row.maybe(),
            comment: row.text(),
            extra: ExtraDetails::new(),
        };
        if !row.text().is_empty() {
            column.extra.insert("Attributes".into(), "identity".into());
        }
        if !row.text().is_empty()
            && let Some(expression) = column.default.take()
        {
            column.extra.insert("Generated as".into(), expression);
        }
        objects[table].columns.push(column);
    }

    // Columns that an index only carries along are not part of its key.
    let keys = if since(session, 11, 0) { "AND k.i < k.indnkeyatts" } else { "" };
    let indnkeyatts = if since(session, 11, 0) { "x.indnkeyatts" } else { "0 AS indnkeyatts" };
    let query = format!(
        "SELECT k.indrelid, i.relname, k.indisprimary, k.indisunique, a.attname
         FROM (SELECT x.indrelid, x.indexrelid, x.indisprimary, x.indisunique, x.indkey,
                 {indnkeyatts}, generate_subscripts(x.indkey, 1) AS i
               FROM {from} JOIN pg_index x ON x.indrelid = c.oid WHERE {filter}) k
         JOIN pg_class i ON i.oid = k.indexrelid
         LEFT JOIN pg_attribute a ON a.attrelid = k.indrelid AND a.attnum = k.indkey[k.i]
           AND a.attnum > 0
         WHERE true {keys} ORDER BY k.indrelid, NOT k.indisprimary, i.relname, k.i"
    );
    for mut row in rows(session, &query).await? {
        let Some(&table) = positions.get(&row.number()) else { continue };
        let (name, primary, unique) = (row.text(), row.yes(), row.yes());
        let indexes = &mut objects[table].indexes;
        if indexes.last().is_none_or(|index: &IndexDef| index.name != name) {
            indexes.push(IndexDef { name, primary, unique, columns: Vec::new() });
        }
        // An index on an expression has no column there.
        if let Some(index) = indexes.last_mut() {
            index.columns.extend(row.maybe());
        }
    }

    let query = format!(
        "SELECT k.conrelid, k.conname, a.attname, fn.nspname, fc.relname, fa.attname
         FROM (SELECT o.conrelid, o.conname, o.confrelid, o.conkey, o.confkey,
                 generate_subscripts(o.conkey, 1) AS i
               FROM {from} JOIN pg_constraint o ON o.conrelid = c.oid
               WHERE {filter} AND o.contype = 'f') k
         JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = k.conkey[k.i]
         JOIN pg_class fc ON fc.oid = k.confrelid JOIN pg_namespace fn ON fn.oid = fc.relnamespace
         JOIN pg_attribute fa ON fa.attrelid = k.confrelid AND fa.attnum = k.confkey[k.i]
         ORDER BY k.conrelid, k.conname, k.i"
    );
    for mut row in rows(session, &query).await? {
        let Some(&table) = positions.get(&row.number()) else { continue };
        let (name, column) = (row.text(), row.text());
        let (referenced_schema, referenced_table) = (row.text(), row.text());
        let keys = &mut objects[table].foreign_keys;
        if keys.last().is_none_or(|key: &ForeignKeyDef| key.name != name) {
            keys.push(ForeignKeyDef {
                name,
                referenced_schema,
                referenced_table,
                ..ForeignKeyDef::default()
            });
        }
        if let Some(key) = keys.last_mut() {
            key.columns.push(column);
            key.referenced_columns.push(row.text());
        }
    }
    Ok(objects)
}

/// Procedures and functions, or only those with one name.
async fn routines(
    session: &mut PostgresSession,
    schema: &str,
    only: Option<&str>,
) -> Result<Vec<ObjectDef>, DbError> {
    let mut filter = format!("n.nspname = {} AND {NOT_INTERNAL}", quote(schema));
    if let Some(name) = only {
        filter += &format!(" AND p.proname = {}", quote(name));
    }
    let from = "pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace";
    let query = format!(
        "SELECT p.oid, {}, p.proname, pg_get_function_identity_arguments(p.oid),
           pg_get_function_result(p.oid), obj_description(p.oid, 'pg_proc'), l.lanname,
           p.provolatile
         FROM {from} JOIN pg_language l ON l.oid = p.prolang WHERE {filter}",
        is_procedure(session)
    );
    let mut objects = Vec::new();
    let mut positions = HashMap::new();
    for mut row in rows(session, &query).await? {
        positions.insert(row.number(), objects.len());
        let mut object = ObjectDef::new(routine_kind(row.yes()), row.text());
        object.variant = row.text();
        object.returns = row.maybe().filter(|_| object.kind == ObjectKind::Function);
        object.comment = row.text();
        object.extra.insert("Language".into(), row.text());
        let changes = match &*row.text() {
            "i" => "immutable",
            "s" => "stable",
            _ => "volatile",
        };
        object.extra.insert("Volatility".into(), changes.into());
        objects.push(object);
    }
    let query = format!(
        "SELECT s.oid, s.names[s.i], format_type(s.types[s.i], NULL), s.modes[s.i]
         FROM (SELECT r.*, generate_series(1, array_upper(r.types, 1)) AS i
               FROM (SELECT p.oid, p.proargnames AS names, p.proargmodes AS modes,
                       coalesce(p.proallargtypes, ARRAY(SELECT unnest(p.proargtypes))) AS types
                     FROM {from} WHERE {filter}) r) s
         ORDER BY s.oid, s.i"
    );
    for mut row in rows(session, &query).await? {
        let Some(&routine) = positions.get(&row.number()) else { continue };
        let (name, type_name) = (row.text(), row.text());
        let mode = match &*row.text() {
            "o" | "t" => ParameterMode::Out,
            "b" => ParameterMode::InOut,
            _ => ParameterMode::In,
        };
        objects[routine].parameters.push(ParameterDef { name, type_name, mode });
    }
    Ok(objects)
}

async fn triggers(
    session: &mut PostgresSession,
    schema: &str,
    only: Option<&str>,
) -> Result<Vec<ObjectDef>, DbError> {
    let mut filter = format!("NOT t.tgisinternal AND n.nspname = {}", quote(schema));
    if let Some(name) = only {
        filter += &format!(" AND t.tgname = {}", quote(name));
    }
    let query = format!(
        "SELECT t.tgname, c.relname, t.tgtype FROM pg_trigger t
         JOIN pg_class c ON c.oid = t.tgrelid JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE {filter}"
    );
    let found = rows(session, &query).await?.map(|mut row| {
        let mut object = ObjectDef::new(ObjectKind::Trigger, row.text());
        object.variant = row.text();
        object.parent = Some(object.variant.clone());
        object.extra.insert("Runs".into(), when(row.number()));
        object
    });
    Ok(found.collect())
}

/// When a trigger runs, from the bits in `pg_trigger.tgtype`.
fn when(bits: u32) -> String {
    let has = |bit: u32| bits & bit != 0;
    let time = if has(2) {
        "before"
    } else if has(64) {
        "instead of"
    } else {
        "after"
    };
    let events = [(4, "insert"), (16, "update"), (8, "delete"), (32, "truncate")];
    let events: Vec<_> = events.iter().filter(|(bit, _)| has(*bit)).map(|(_, e)| *e).collect();
    format!("{time} {}", events.join(" or "))
}

/// The statement that creates an object.
async fn source(
    session: &mut PostgresSession,
    schema: &str,
    object: &ObjectName,
) -> Result<String, DbError> {
    let (in_schema, name) = (quote(schema), quote(&object.name));
    let relation = format!(
        "FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE {RELATIONS} AND n.nspname = {in_schema} AND c.relname = {name}"
    );
    let query = match object.kind {
        ObjectKind::Table => return table_source(session, schema, &object.name).await,
        ObjectKind::View => format!(
            "SELECT 'CREATE ' || CASE c.relkind WHEN 'm' THEN 'MATERIALIZED ' ELSE '' END
               || 'VIEW ' || quote_ident(n.nspname) || '.' || quote_ident(c.relname)
               || E' AS\\n' || pg_get_viewdef(c.oid, true) {relation}"
        ),
        ObjectKind::Procedure | ObjectKind::Function => {
            // The server cannot write out an aggregate.
            let plain = if since(session, 11, 0) { "p.prokind <> 'a'" } else { "NOT p.proisagg" };
            format!(
                "SELECT pg_get_functiondef(p.oid)
                 FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
                 WHERE {plain} AND n.nspname = {in_schema} AND p.proname = {name}
                   AND pg_get_function_identity_arguments(p.oid) = {}",
                quote(&object.variant)
            )
        }
        ObjectKind::Trigger => format!(
            "SELECT pg_get_triggerdef(t.oid) FROM pg_trigger t
             JOIN pg_class c ON c.oid = t.tgrelid JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = {in_schema} AND t.tgname = {name} AND c.relname = {}",
            quote(&object.variant)
        ),
    };
    let row = rows(session, &query).await?.next();
    row.and_then(|mut row| row.maybe()).ok_or_else(|| {
        DbError::new(Stage::Statement, "The server has no definition of this object to show.")
    })
}

/// The server cannot write out a table, so this puts it together from what the
/// server says about its parts.
async fn table_source(
    session: &mut PostgresSession,
    schema: &str,
    name: &str,
) -> Result<String, DbError> {
    let missing = || DbError::new(Stage::Statement, "This table does not exist any more.");
    let table = tables(session, schema, Some(name)).await?.into_iter().next();
    let table = table.ok_or_else(missing)?;
    let filter = format!(
        "FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         JOIN {{}} WHERE n.nspname = {} AND c.relname = {}",
        quote(schema),
        quote(name)
    );
    let mut lines: Vec<String> = table
        .columns
        .iter()
        .map(|column| {
            let mut line = format!("  {} {}", quote_name(&column.name), column.type_name);
            if !column.nullable {
                line += " NOT NULL";
            }
            if let Some(default) = &column.default {
                line += &format!(" DEFAULT {default}");
            }
            if let Some(expression) = column.extra.get("Generated as") {
                line += &format!(" GENERATED ALWAYS AS ({expression}) STORED");
            }
            if column.extra.get("Attributes").is_some_and(|a| a == "identity") {
                line += " GENERATED BY DEFAULT AS IDENTITY";
            }
            line
        })
        .collect();
    let from = filter.replace("{}", "pg_constraint o ON o.conrelid = c.oid");
    // `NOT NULL` is a constraint too since version 18, and is there already.
    let query = format!(
        "SELECT o.conname, pg_get_constraintdef(o.oid) {from} AND o.contype NOT IN ('t', 'n')
         ORDER BY o.contype <> 'p', o.conname"
    );
    for mut row in rows(session, &query).await? {
        lines.push(format!("  CONSTRAINT {} {}", quote_name(&row.text()), row.text()));
    }
    let mut text = format!(
        "-- Put together by Raptor. Sequences, storage options and permissions are left out.\n\
         CREATE TABLE {}.{} (\n{}\n);\n",
        quote_name(schema),
        quote_name(name),
        lines.join(",\n")
    );
    let from = filter.replace("{}", "pg_index x ON x.indrelid = c.oid");
    let query = format!(
        "SELECT pg_get_indexdef(x.indexrelid) {from} AND NOT EXISTS
           (SELECT 1 FROM pg_constraint o WHERE o.conindid = x.indexrelid AND o.contype <> 'f')
         ORDER BY 1"
    );
    for mut row in rows(session, &query).await? {
        text += &format!("{};\n", row.text());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_triggers_bits_say_when_it_runs() {
        assert_eq!(when(1 | 4), "after insert");
        assert_eq!(when(1 | 2 | 4 | 16), "before insert or update");
        assert_eq!(when(1 | 64 | 8), "instead of delete");
        assert_eq!(when(32), "after truncate");
    }
}
