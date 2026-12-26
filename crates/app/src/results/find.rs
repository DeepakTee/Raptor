//! Finding values in the rows that are loaded (FND-1 to FND-5).

use std::fmt;

use serde::{Deserialize, Serialize};

/// What to look for in a result.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Find {
    /// Values that contain this text, without regard to case. Bytes are searched
    /// as `0x…`, and `NULL` never matches.
    Text(String),
    /// Values of one column that equal the value of a cell. `NULL` finds `NULL`.
    Same {
        /// The cell's row, as the server sent it and not as it is shown.
        row: u64,
        /// Its column.
        column: usize,
    },
}

impl fmt::Debug for Find {
    /// Only the kind, because the text may be a value (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Text",
            Self::Same { .. } => "Same",
        })
    }
}
