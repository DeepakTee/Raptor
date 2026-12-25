//! What the server's own schemas hold. They are not read from the server: they
//! are the same everywhere, and large. `scripts/system-schemas.sh` writes the files.

use raptor_catalog::{
    ColumnDef, ObjectDef, ObjectKind, ParameterDef, ParameterMode, SchemaDef, ServerVersion,
};

use super::introspect::enum_values;

pub(super) const NAMES: [&str; 4] = ["information_schema", "mysql", "performance_schema", "sys"];

/// The definition of one of [`NAMES`], for the closest version there is.
pub(super) fn schema(name: &str, version: ServerVersion) -> Option<SchemaDef> {
    let text = match (version.major, version.minor) {
        (..=8, ..=0) | (..=7, _) => include_str!("80.txt"),
        (8, _) => include_str!("84.txt"),
        _ => include_str!("97.txt"),
    };
    let start = text.find(&format!("# {name}\n"))?;
    let mut lines = text[start..].lines();
    lines.next();
    let mut objects: Vec<ObjectDef> = Vec::new();
    for line in lines.take_while(|l| !l.starts_with('#')) {
        if let Some(detail) = line.strip_prefix(' ') {
            let object = objects.last_mut()?;
            add_detail(object, detail)?;
            continue;
        }
        let (kind, rest) = line.split_once(' ')?;
        let (kind, name, returns) = match kind {
            "T" => (ObjectKind::Table, rest, None),
            "V" => (ObjectKind::View, rest, None),
            "P" => (ObjectKind::Procedure, rest, None),
            _ => {
                let (name, returns) = rest.split_once('\t')?;
                (ObjectKind::Function, name, Some(returns.to_owned()))
            }
        };
        objects.push(ObjectDef { returns, ..ObjectDef::new(kind, name) });
    }
    Some(SchemaDef {
        name: name.into(),
        objects,
        ignores_case: name == "information_schema",
        ..SchemaDef::default()
    })
}

fn add_detail(object: &mut ObjectDef, line: &str) -> Option<()> {
    let (name, type_name) = line.split_once('\t')?;
    if object.kind.is_relation() {
        let shown = type_name.strip_suffix('?');
        let type_name = shown.unwrap_or(type_name).to_owned();
        object.columns.push(ColumnDef {
            name: name.into(),
            nullable: shown.is_some(),
            allowed_values: enum_values(&type_name),
            type_name,
            ..ColumnDef::default()
        });
    } else {
        let (mode, name) = name.split_once(' ')?;
        object.parameters.push(ParameterDef {
            name: name.into(),
            type_name: type_name.into(),
            mode: match mode {
                "OUT" => ParameterMode::Out,
                "INOUT" => ParameterMode::InOut,
                _ => ParameterMode::In,
            },
        });
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_version_has_every_schema() {
        for version in [(8, 0), (8, 4), (9, 7), (10, 1)] {
            let version = ServerVersion::new(version.0, version.1, 0);
            let schemas = NAMES.map(|name| schema(name, version).unwrap());
            for (schema, least) in schemas.iter().zip([70, 30, 100, 100]) {
                assert!(schema.objects.len() >= least, "{} {version}", schema.name);
                let empty = |o: &&ObjectDef| o.kind.is_relation() && o.columns.is_empty();
                assert_eq!(schema.objects.iter().find(empty), None);
            }
            let find = |schema: &SchemaDef, name: &str| {
                schema.objects.iter().find(|o| o.name == name).unwrap().clone()
            };
            let columns = find(&schemas[0], "COLUMNS");
            assert!(columns.columns.iter().any(|c| c.name == "COLUMN_NAME" && c.nullable));
            let format = find(&schemas[3], "format_statement");
            assert_eq!(format.returns.as_deref(), Some("longtext"));
            assert_eq!(format.parameters[0].name, "statement");
        }
        assert!(schema("shop", ServerVersion::new(8, 4, 0)).is_none());
    }
}
