//! Lexer, splitter, parser, scope and completion. Pure: no UI, Tokio, network or driver.
//!
//! Callers hold a [`Language`] and never name a dialect. They live in [`mysql`] and
//! [`postgres`].

mod completion;
mod diagnostic;
mod language;
pub mod mysql;
mod part;
pub mod postgres;
mod query;
mod span;
mod split;
mod statement;
mod token;

pub use completion::{
    CompletionItem, CompletionList, CompletionRequest, CompletionTrigger, ItemKind, NamedQuery,
};
pub use diagnostic::{Diagnostic, DiagnosticKind};
pub use language::Language;
pub use span::Span;
pub use statement::{RowLimit, StatementFacts, StatementKind, StatementSpan};
pub use token::{Token, TokenKind};
