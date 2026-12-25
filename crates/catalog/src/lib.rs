//! Immutable schema snapshot and its indexes. Pure: no UI, Tokio, network or driver.
//!
//! [`CatalogDelta`] is what introspection returns. A [`CatalogSnapshot`] is what
//! completion and the schema tree read. Ids are valid only for the snapshot that
//! returned them; use names to refer to an object for longer.

mod delta;
mod object;
mod settings;
mod snapshot;

pub use delta::{
    CatalogDelta, ColumnDef, ForeignKeyDef, IndexDef, ObjectDef, ObjectName, ParameterDef,
    ParameterMode, SchemaChange, SchemaDef, SchemaNames,
};
pub use object::{ColumnId, ExtraDetails, LoadStage, ObjectId, ObjectKind, SchemaId};
pub use settings::{NameCase, ServerSettings, ServerVersion};
pub use snapshot::{CatalogSnapshot, CatalogVersion};
