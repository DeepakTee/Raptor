use serde::{Deserialize, Serialize};

use crate::Span;

/// What is wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiagnosticKind {
    /// The schema has fully loaded and has no such table.
    UnknownTable,
    /// Every source in scope has fully loaded and none has such a column.
    UnknownColumn,
}

/// A problem to underline. Reported only when certain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// What to underline.
    pub span: Span,
    /// What is wrong.
    pub kind: DiagnosticKind,
    /// One plain sentence.
    pub message: String,
}
