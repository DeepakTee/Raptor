//! What a result's columns are.

use mysql_async::{Column, consts::ColumnFlags, consts::ColumnType};

use crate::{ColumnMeta, Origin, SourceColumn, ValueKind};

/// The character set number that means "bytes, not text".
const BINARY: u16 = 63;

pub(super) fn meta(column: &Column) -> ColumnMeta {
    use ColumnType::*;
    let flags = column.flags();
    let binary = column.character_set() == BINARY;
    let text = |text: &'static str, bytes: &'static str| {
        if binary { (bytes, ValueKind::Binary) } else { (text, ValueKind::Text) }
    };
    let (name, kind) = match column.column_type() {
        MYSQL_TYPE_TINY => ("tinyint", ValueKind::Integer),
        MYSQL_TYPE_SHORT => ("smallint", ValueKind::Integer),
        MYSQL_TYPE_INT24 => ("mediumint", ValueKind::Integer),
        MYSQL_TYPE_LONG => ("int", ValueKind::Integer),
        MYSQL_TYPE_LONGLONG => ("bigint", ValueKind::Integer),
        MYSQL_TYPE_YEAR => ("year", ValueKind::Integer),
        MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => ("decimal", ValueKind::Decimal),
        MYSQL_TYPE_FLOAT => ("float", ValueKind::Float),
        MYSQL_TYPE_DOUBLE => ("double", ValueKind::Float),
        MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE => ("date", ValueKind::Temporal),
        MYSQL_TYPE_TIME | MYSQL_TYPE_TIME2 => ("time", ValueKind::Temporal),
        MYSQL_TYPE_DATETIME | MYSQL_TYPE_DATETIME2 => ("datetime", ValueKind::Temporal),
        MYSQL_TYPE_TIMESTAMP | MYSQL_TYPE_TIMESTAMP2 => ("timestamp", ValueKind::Temporal),
        MYSQL_TYPE_JSON => ("json", ValueKind::Json),
        MYSQL_TYPE_BIT => ("bit", ValueKind::Binary),
        MYSQL_TYPE_GEOMETRY => ("geometry", ValueKind::Binary),
        MYSQL_TYPE_ENUM => ("enum", ValueKind::Text),
        MYSQL_TYPE_SET => ("set", ValueKind::Text),
        MYSQL_TYPE_STRING if flags.contains(ColumnFlags::ENUM_FLAG) => ("enum", ValueKind::Text),
        MYSQL_TYPE_STRING if flags.contains(ColumnFlags::SET_FLAG) => ("set", ValueKind::Text),
        MYSQL_TYPE_STRING => text("char", "binary"),
        MYSQL_TYPE_VARCHAR | MYSQL_TYPE_VAR_STRING => text("varchar", "varbinary"),
        MYSQL_TYPE_TINY_BLOB | MYSQL_TYPE_MEDIUM_BLOB | MYSQL_TYPE_LONG_BLOB | MYSQL_TYPE_BLOB => {
            text("text", "blob")
        }
        MYSQL_TYPE_NULL => ("null", ValueKind::Text),
        _ => text("text", "binary"),
    };
    let unsigned = flags.contains(ColumnFlags::UNSIGNED_FLAG)
        && matches!(kind, ValueKind::Integer | ValueKind::Decimal | ValueKind::Float)
        && name != "year";
    let table = column.table_str();
    ColumnMeta {
        name: column.name_str().into_owned(),
        type_name: if unsigned { format!("{name} unsigned") } else { name.into() },
        kind,
        table: (!table.is_empty()).then(|| table.into_owned()),
        origin: origin(column),
    }
}

/// The server looks through derived tables and CTEs, but not through views. An
/// expression has no names.
fn origin(column: &Column) -> Option<Origin> {
    let names = [column.schema_str(), column.org_table_str(), column.org_name_str()];
    if names.iter().any(|name| name.is_empty()) {
        return None;
    }
    let [schema, table, column] = names.map(std::borrow::Cow::into_owned);
    Some(Origin::Named(SourceColumn { schema, table, column }))
}
