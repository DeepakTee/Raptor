//! Immutable schema snapshot and its indexes. Pure: no UI, Tokio, network or driver.
//!
//! [`CatalogDelta`] is what introspection returns. A [`CatalogSnapshot`] is what
//! completion and the schema tree read. [`Catalog`] holds the current snapshot
//! and swaps it whole. Ids are valid only for the snapshot that returned them;
//! use names to refer to an object for longer.

mod delta;
mod holder;
mod name;
mod object;
mod part;
mod settings;
mod snapshot;
#[cfg(feature = "test-support")]
pub mod test_support;
mod view;

pub use delta::{
    CatalogDelta, ColumnDef, ForeignKeyDef, IndexDef, ObjectDef, ObjectName, ParameterDef,
    ParameterMode, SchemaChange, SchemaDef, SchemaNames,
};
pub use holder::Catalog;
pub use name::{NameMatch, match_name};
pub use object::{ColumnId, ExtraDetails, LoadStage, ObjectId, ObjectKind, SchemaId};
pub use settings::{NameCase, ServerSettings, ServerVersion};
pub use snapshot::{CatalogSnapshot, CatalogVersion};
pub use view::{ColumnView, ForeignKeyView, IndexView, ObjectView, SchemaView};
