//! Sessions, tunnels and introspection. The only crate that owns Tokio.
//!
//! An [`Engine`] opens [`Session`]s over a [`Route`], which a [`Transport`]
//! provides. Nothing in this interface belongs to one database.

mod connect;
mod engine;
mod error;
mod result;
mod transport;

pub use connect::{ConnectSpec, HostPort, TlsMode, TlsSettings};
pub use engine::{
    Canceller, Capabilities, Engine, IntrospectScope, IntrospectStep, RunId, Session, Statement,
};
pub use error::{DbError, ErrorKind, Stage};
pub use result::{
    ColumnMeta, Limits, ResultPart, ResultSink, RowBatch, RunSummary, StopReason, ValueKind,
    Warning,
};
pub use transport::{Route, Transport};
// Re-exported so callers build secrets with the same type (SEC-1).
pub use secrecy;

// Linked from the start so the pinned stack is built and checked as a whole.
// Remove a line once the crate uses that dependency for real.
use mysql_async as _;
use russh as _;
