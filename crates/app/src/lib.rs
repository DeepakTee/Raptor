//! The service layer and the only entry point for front ends. No UI dependency.
//!
//! A front end sends a [`Request`] to a [`Service`], gets a [`JobId`] back, and
//! reads what happens from an [`EventStream`]. All of it is plain data that can
//! be serialized, so a front end may live in another process.

mod command;
mod connection;
mod core;
mod event;
mod jobs;
mod local;
mod policy;
mod pool;
mod profiles;
mod question;
mod service;

pub use self::core::{Dialect, EngineKind, Timing};
pub use command::{Actor, Command, JobId, ProfileId, Request, ResultHandle, TabId};
pub use event::{CellValue, Event, EventKind, Refusal, ServiceError};
pub use local::{LocalService, Setup};
pub use profiles::usual_tls;
pub use question::{Answer, Question, Secret};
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

pub use raptor_store::{
    Folders, Profile, SecretKind, SshJump, SshLogin, SshProfile, TlsChoice, TlsProfile,
    record_crashes,
};

/// The product name. Every front end reads it from here.
pub const PRODUCT_NAME: &str = "Raptor";
