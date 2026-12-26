//! The service layer and the only entry point for front ends. No UI dependency.
//!
//! A front end sends a [`Request`] to a [`Service`], gets a [`JobId`] back, and
//! reads what happens from an [`EventStream`]. All of it is plain data that can
//! be serialized, so a front end may live in another process.

mod command;
mod connection;
mod core;
mod event;
mod favorites;
mod files;
mod jobs;
mod keys;
mod local;
mod policy;
mod pool;
mod profiles;
mod question;
mod results;
mod run;
#[cfg(feature = "samples")]
pub mod samples;
mod service;
mod tabs;

pub use self::core::{Dialect, EngineKind, Timing};
pub use command::{Actor, Command, JobId, ProfileId, Request, ResultHandle, RunPart, TabId};
pub use event::{
    CellValue, Event, EventKind, Inspection, NeededValue, Refusal, ServiceError, TabSession,
};
pub use favorites::FavoriteProblem;
pub use files::{
    FileCommand, FileEvent, KeepText, OpenFile, ReadSettings, Restored, SaveProblem, SaveText,
};
pub use keys::{KeyName, KeyOffer, KeyWay, NoKey};
pub use local::{LocalService, Setup};
pub use profiles::usual_tls;
pub use question::{Answer, Question, Secret};
pub use results::{
    CopyFormat, End, Find, Matches, Selection, Shown, SortBy, StoredResult, Tally, View,
    indent_json,
};
pub use run::statement_at;
pub use service::{EventStream, Service};
pub use tabs::{Ask, Choice, Step, Tab, Tabs, Texts, Why};

// Front ends may depend only on this crate (DECISIONS.md entry 5).
pub use raptor_catalog as catalog;
pub use raptor_db::{
    Capabilities, ColumnMeta, DbError, ErrorKind, Explains, IntrospectScope, IntrospectStep,
    Limits, Measured, Plan, RunSummary, Stage, Step as PlanStep, StopReason, ValueKind, Warning,
};
pub use raptor_sql::{
    CompletionItem, CompletionList, CompletionTrigger, Definition, Diagnostic, DiagnosticKind,
    ItemKind, Literal, NoPlan, Span, StatementFacts, StatementKind, StatementSpan, Token,
    TokenKind, ValueHint, ValueProblem,
};

pub use raptor_store::{
    Autosave, ClosedScratch, Favorite, Folders, How, Instance, LineEnding, PastEnd, PastRun,
    Profile, Replaces, SecretKind, SessionState, Settings, SshJump, SshLogin, SshProfile, Stamp,
    TabState, TextFormat, ThemeFile, TlsChoice, TlsProfile, WindowPlace, record_crashes, same_file,
};

/// The product name. Every front end reads it from here.
pub const PRODUCT_NAME: &str = "Raptor";
