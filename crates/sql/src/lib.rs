//! Lexer, splitter, parser, scope and completion. Pure: no UI, Tokio, network or driver.
//!
//! Callers hold a [`Language`] and never name a dialect. They live in [`mysql`] and
//! [`postgres`].

mod completion;
mod definition;
mod diagnostic;
mod explain;
mod language;
pub mod mysql;
mod part;
mod placeholder;
pub mod postgres;
mod query;
mod rows;
mod span;
mod split;
mod statement;
mod token;

pub use completion::{
    CompletionItem, CompletionList, CompletionRequest, CompletionTrigger, ItemKind, NamedQuery,
};
pub use definition::Definition;
pub use diagnostic::{Diagnostic, DiagnosticKind};
pub use explain::{Explainable, NoPlan};
pub use language::Language;
pub use placeholder::{Filled, Literal, Placeholder, ValueHint, ValueProblem};
pub use rows::RowSource;
pub use span::Span;
pub use statement::{RowLimit, StatementFacts, StatementKind, StatementSpan};
pub use token::{Token, TokenKind};
