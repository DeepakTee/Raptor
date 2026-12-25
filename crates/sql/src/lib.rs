//! Lexer, splitter, parser, scope and completion. Pure: no UI, Tokio, network or driver.
//!
//! Callers hold a [`Language`] and never name a dialect. MySQL lives in [`mysql`].

mod completion;
mod diagnostic;
mod language;
pub mod mysql;
mod span;
mod statement;
mod token;

pub use completion::{
    CompletionItem, CompletionList, CompletionRequest, CompletionTrigger, ItemKind,
};
pub use diagnostic::{Diagnostic, DiagnosticKind};
pub use language::Language;
pub use span::Span;
pub use statement::{RowLimit, StatementFacts, StatementKind, StatementSpan};
pub use token::{Token, TokenKind};
