//! The service layer and the only entry point for front ends. No UI dependency.
//!
//! A front end sends a [`Request`] to a [`Service`], gets a [`JobId`] back, and
//! reads what happens from an [`EventStream`]. All of it is plain data that can
//! be serialized, so a front end may live in another process.

mod command;
mod event;
mod jobs;
mod local;
mod policy;
mod pool;
mod service;

pub use command::{Actor, Command, JobId, ProfileId, Request, ResultHandle, TabId};
pub use event::{CellValue, Event, EventKind, Refusal, ServiceError};
pub use local::{Dialect, LocalService, Setup};
pub use service::{EventStream, Service};

// Front ends may depend only on this crate (DECISIONS.md entry 5).
pub use raptor_catalog as catalog;
pub use raptor_db::{
    Capabilities, ColumnMeta, DbError, ErrorKind, IntrospectScope, IntrospectStep, Limits,
    RunSummary, Stage, StopReason, ValueKind, Warning,
};
pub use raptor_sql::{
    CompletionItem, CompletionList, CompletionTrigger, Diagnostic, DiagnosticKind, ItemKind, Span,
    StatementFacts, StatementKind, StatementSpan, Token, TokenKind,
};

use raptor_store as _; // used from M2-2

/// The product name. Every front end reads it from here.
pub const PRODUCT_NAME: &str = "Raptor";
