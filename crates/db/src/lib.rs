//! Sessions, tunnels and introspection. The only crate that owns Tokio.
//!
//! An [`Engine`] opens [`Session`]s over a [`Route`], which a [`Transport`]
//! provides. Nothing in this interface belongs to one database. Call its async
//! functions from work started with [`spawn`].

mod connect;
mod control;
mod engine;
mod error;
pub mod mysql;
mod plan;
pub mod postgres;
mod queue;
mod result;
mod runtime;
pub mod ssh;
mod transport;
mod uri;

pub use connect::{ConnectSpec, HostPort, TlsMode, TlsSettings};
pub use engine::{
    Canceller, Capabilities, Engine, Explains, IntrospectScope, IntrospectStep, PlanGuard,
    RowLimitUse, RunId, ServerInfo, Session, SessionContext, Statement,
};
pub use error::{DbError, ErrorKind, Stage};
pub use plan::{Measured, Plan, Step};
pub use queue::LoadQueue;
pub use result::{
    ColumnMeta, Limits, Origin, ResultPart, ResultSink, RowBatch, RunSummary, SourceColumn,
    StopReason, ValueKind, Warning,
};
pub use runtime::{Stopped, Task, block_on, sleep, spawn, timeout};
pub use transport::{Direct, Route, Transport};
pub use uri::{ConnectionUri, UriError};
// Re-exported so callers build secrets with the same type (SEC-1).
pub use secrecy;
