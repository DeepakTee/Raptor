use raptor_catalog::ObjectName;
use serde::{Deserialize, Serialize};

use crate::Span;

/// What a name in a statement stands for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Definition {
    /// The place in the text that introduces it, such as an alias.
    Place(Span),
    /// Something in the database.
    Object {
        /// The schema that holds it.
        schema: String,
        /// The table, view or routine.
        object: ObjectName,
        /// The column of it, if the name is one.
        column: Option<String>,
    },
}
