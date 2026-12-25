use serde::{Deserialize, Serialize};

use crate::{ExtraDetails, ObjectKind, ServerSettings};

/// What one introspection step learned. Applying it yields a new snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogDelta {
    /// Set when the step also read the server's settings.
    pub settings: Option<ServerSettings>,
    /// Applied in order.
    pub changes: Vec<SchemaChange>,
}

/// One change to the catalog. Each carries whole schemas or whole objects, so a
/// step that fails partway has nothing half-finished to publish (CAT-8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaChange {
    /// Stage 1: every visible schema. Those not listed are removed. A schema
    /// whose object names have not changed keeps its structure.
    Names(Vec<SchemaNames>),
    /// Stage 2: replaces one schema.
    Structure(SchemaDef),
    /// Adds or replaces one object, after a DDL statement or a manual refresh.
    Object {
        /// The schema that holds it.
        schema: String,
        /// The object as it is now.
        object: ObjectDef,
    },
    /// Removes one object.
    ObjectRemoved {
        /// The schema that held it.
        schema: String,
        /// The object that is gone.
        object: ObjectName,
    },
    /// Stage 3: the definition of one view, routine or trigger.
    Source {
        /// The schema that holds it.
        schema: String,
        /// The object.
        object: ObjectName,
        /// Its definition.
        text: String,
    },
}

/// A schema and the names of what it holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaNames {
    /// The schema's name.
    pub name: String,
    /// Everything in it.
    pub objects: Vec<ObjectName>,
}

/// What identifies an object within a schema.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ObjectName {
    /// What it is.
    pub kind: ObjectKind,
    /// Its name, without quotes.
    pub name: String,
    /// Tells objects of one kind and name apart: a function's argument types, or
    /// a trigger's table. Empty where the server allows a name only once.
    pub variant: String,
}

impl ObjectName {
    /// The name of an object that has no variants.
    pub fn new(kind: ObjectKind, name: impl Into<String>) -> Self {
        Self { kind, name: name.into(), variant: String::new() }
    }
}

/// A schema with its full structure.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaDef {
    /// The schema's name.
    pub name: String,
    /// Everything in it.
    pub objects: Vec<ObjectDef>,
    /// Its name and those of its tables ignore case, whatever the server's
    /// setting. True for `information_schema`.
    pub ignores_case: bool,
    /// Anything else worth showing.
    pub extra: ExtraDetails,
}

/// A table, view, routine or trigger. Fields that do not apply stay empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectDef {
    /// What it is.
    pub kind: ObjectKind,
    /// Its name, without quotes.
    pub name: String,
    /// See [`ObjectName::variant`].
    pub variant: String,
    /// The table a trigger belongs to.
    pub parent: Option<String>,
    /// The comment stored with it. Untrusted text.
    pub comment: String,
    /// Columns in table order.
    pub columns: Vec<ColumnDef>,
    /// Indexes, including the primary key.
    pub indexes: Vec<IndexDef>,
    /// Foreign keys declared on this table.
    pub foreign_keys: Vec<ForeignKeyDef>,
    /// Routine parameters in order.
    pub parameters: Vec<ParameterDef>,
    /// A function's return type.
    pub returns: Option<String>,
    /// The definition, once loaded.
    pub source: Option<String>,
    /// Anything else worth showing.
    pub extra: ExtraDetails,
}

impl ObjectDef {
    /// An object of which only the name and kind are known.
    pub fn new(kind: ObjectKind, name: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
            variant: String::new(),
            parent: None,
            comment: String::new(),
            columns: Vec::new(),
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            parameters: Vec::new(),
            returns: None,
            source: None,
            extra: ExtraDetails::new(),
        }
    }

    /// Its kind and name.
    pub fn object_name(&self) -> ObjectName {
        ObjectName { kind: self.kind, name: self.name.clone(), variant: self.variant.clone() }
    }
}

/// A column.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnDef {
    /// Its name, without quotes.
    pub name: String,
    /// The full type as the server writes it, such as `decimal(10,2)`.
    pub type_name: String,
    /// Whether it accepts `NULL`.
    pub nullable: bool,
    /// The default, as the server writes it.
    pub default: Option<String>,
    /// The allowed values of an enumerated type, without quotes.
    pub allowed_values: Vec<String>,
    /// The comment stored with it. Untrusted text.
    pub comment: String,
    /// Anything else worth showing.
    pub extra: ExtraDetails,
}

/// An index or key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexDef {
    /// Its name.
    pub name: String,
    /// Whether it is the primary key.
    pub primary: bool,
    /// Whether it rejects duplicates.
    pub unique: bool,
    /// Column names in index order. Leaves out expressions.
    pub columns: Vec<String>,
}

/// A foreign key declared on a table.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeignKeyDef {
    /// The constraint's name.
    pub name: String,
    /// Columns of the declaring table.
    pub columns: Vec<String>,
    /// The schema of the table it points to.
    pub referenced_schema: String,
    /// The table it points to.
    pub referenced_table: String,
    /// The columns it points to, paired with `columns`.
    pub referenced_columns: Vec<String>,
}

/// Which way a routine parameter passes its value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParameterMode {
    /// Into the routine.
    #[default]
    In,
    /// Out of the routine.
    Out,
    /// Both.
    InOut,
}

/// A routine parameter.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParameterDef {
    /// Its name.
    pub name: String,
    /// The full type as the server writes it.
    pub type_name: String,
    /// Which way it passes its value.
    pub mode: ParameterMode,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deltas_survive_serialization() {
        let mut table = ObjectDef::new(ObjectKind::Table, "orders");
        table.columns.push(ColumnDef {
            name: "status".into(),
            type_name: "enum('new','paid')".into(),
            allowed_values: vec!["new".into(), "paid".into()],
            ..ColumnDef::default()
        });
        let delta = CatalogDelta {
            settings: Some(ServerSettings::default()),
            changes: vec![
                SchemaChange::Names(vec![SchemaNames { name: "shop".into(), objects: vec![] }]),
                SchemaChange::Structure(SchemaDef {
                    name: "shop".into(),
                    objects: vec![table],
                    ..SchemaDef::default()
                }),
            ],
        };
        let json = serde_json::to_string(&delta).unwrap();
        assert_eq!(serde_json::from_str::<CatalogDelta>(&json).unwrap(), delta);
    }
}
