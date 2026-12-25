use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A schema's position in one snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SchemaId(pub u32);

/// A table, view, routine or trigger in one snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ObjectId {
    /// The schema that holds it.
    pub schema: SchemaId,
    /// Its position in that schema.
    pub index: u32,
}

/// A column of a table or view in one snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ColumnId {
    /// The table or view that holds it.
    pub object: ObjectId,
    /// Its zero-based position in the table.
    pub index: u32,
}

/// What an object is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ObjectKind {
    /// A base table.
    Table,
    /// A view.
    View,
    /// A stored procedure.
    Procedure,
    /// A stored function.
    Function,
    /// A trigger. Its parent is a table.
    Trigger,
}

impl ObjectKind {
    /// Whether it can stand in a `FROM` clause.
    pub fn is_relation(self) -> bool {
        matches!(self, Self::Table | Self::View)
    }
}

/// How much of a schema has loaded (CAT-4). Later stages include earlier ones.
///
/// The source stage is per object: see [`ObjectDef::source`](crate::ObjectDef::source).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum LoadStage {
    /// Object names only. Columns are unknown, not absent.
    #[default]
    Names,
    /// Columns, keys, indexes and parameters.
    Structure,
}

/// Details without a field of their own, by display name (CAT-6).
pub type ExtraDetails = BTreeMap<String, String>;
