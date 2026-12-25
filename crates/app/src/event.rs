use std::{fmt, time::SystemTime};

use raptor_catalog::{CatalogVersion, ObjectDef};
use raptor_db::{ColumnMeta, DbError, RunSummary};
use raptor_sql::{CompletionList, Diagnostic, StatementKind, StatementSpan, Token};
use raptor_store::Profile;
use serde::{Deserialize, Serialize};

use crate::{FileEvent, JobId, ProfileId, Question, ResultHandle, Secret};

/// Something that happened while doing a job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// The job it belongs to.
    pub job: JobId,
    /// What happened.
    pub kind: EventKind,
}

/// What happened. A job ends with exactly one `Finished` or `Failed`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum EventKind {
    /// Something happened to files.
    File(FileEvent),
    /// Every saved profile, now or after a change.
    Profiles(Vec<Profile>),
    /// The job waits until the user has answered.
    Asked(Question),
    /// The Keychain cannot be used, so the secrets are kept only until the app
    /// closes.
    SecretsNotSaved,
    /// The answer to `TestConnection`.
    Tested {
        /// The server's version, as the server writes it.
        server_version: String,
        /// Whether the connection is encrypted.
        encrypted: bool,
    },
    /// The answer to `ReadUri`.
    UriRead {
        /// The profile, filled in.
        profile: Box<Profile>,
        /// The URI's password. It belongs in the Keychain.
        password: Option<Secret>,
        /// Names of parameters that have no effect here.
        ignored: Vec<String>,
        /// Plain sentences on where the result differs from the URI.
        notices: Vec<String>,
    },
    /// The answer to `WriteUri`.
    UriWritten(String),
    /// The answer to `ListSshHosts`.
    SshHosts(Vec<String>),
    /// A profile is connected.
    Connected {
        /// The profile.
        profile: ProfileId,
        /// The server's version, as the server writes it.
        server_version: String,
        /// Whether the connection is encrypted.
        encrypted: bool,
    },
    /// A profile's sessions are closed.
    Disconnected {
        /// The profile.
        profile: ProfileId,
    },
    /// A new catalog is ready to read.
    CatalogChanged {
        /// The profile it belongs to.
        profile: ProfileId,
        /// Its version.
        version: CatalogVersion,
        /// The last refresh failed, so this may be out of date.
        stale: bool,
        /// When everything was last read from the server.
        refreshed: Option<SystemTime>,
    },
    /// The answer to `Complete`.
    Completed(CompletionList),
    /// The answer to `Inspect`.
    Inspected(Box<Inspection>),
    /// The answer to `Describe`.
    Described(Box<ObjectDef>),
    /// A result set begins.
    ResultStarted {
        /// Names the result from now on.
        result: ResultHandle,
        /// Its columns.
        columns: Vec<ColumnMeta>,
    },
    /// More rows can be fetched.
    RowsStored {
        /// The result.
        result: ResultHandle,
        /// How many rows it holds now.
        total: u64,
    },
    /// The answer to `FetchRows`.
    Rows {
        /// The result.
        result: ResultHandle,
        /// The first row returned, counted from zero.
        start: u64,
        /// The values, row by row.
        rows: Vec<Vec<CellValue>>,
    },
    /// The job is done.
    Finished {
        /// How the statement ended, if the job ran one.
        summary: Option<RunSummary>,
    },
    /// The job stopped early.
    Failed(ServiceError),
}

impl fmt::Debug for EventKind {
    /// Only the name: the rest holds values and schema names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(_) => f.write_str("File"),
            Self::Profiles(_) => f.write_str("Profiles"),
            Self::Asked(_) => f.write_str("Asked"),
            Self::SecretsNotSaved => f.write_str("SecretsNotSaved"),
            Self::Tested { .. } => f.write_str("Tested"),
            Self::UriRead { .. } => f.write_str("UriRead"),
            Self::UriWritten(_) => f.write_str("UriWritten"),
            Self::SshHosts(_) => f.write_str("SshHosts"),
            Self::Disconnected { .. } => f.write_str("Disconnected"),
            Self::Connected { .. } => f.write_str("Connected"),
            Self::CatalogChanged { .. } => f.write_str("CatalogChanged"),
            Self::Completed(_) => f.write_str("Completed"),
            Self::Inspected(_) => f.write_str("Inspected"),
            Self::Described(_) => f.write_str("Described"),
            Self::ResultStarted { .. } => f.write_str("ResultStarted"),
            Self::RowsStored { .. } => f.write_str("RowsStored"),
            Self::Rows { .. } => f.write_str("Rows"),
            Self::Finished { .. } => f.write_str("Finished"),
            Self::Failed(error) => f.debug_tuple("Failed").field(error).finish(),
        }
    }
}

/// What is known about a document.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Inspection {
    /// Copied from the command.
    pub document_version: u64,
    /// Every token, for its color. They touch and cover all of the text.
    pub tokens: Vec<Token>,
    /// The statements, in order.
    pub statements: Vec<StatementSpan>,
    /// Names that certainly do not exist.
    pub diagnostics: Vec<Diagnostic>,
}

/// A value from a result. Numbers are text, so that none loses a digit (API-4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellValue {
    /// `NULL`, which is never an empty text (RES-3).
    Null,
    /// Text, or a number, date or JSON exactly as the server wrote it.
    Text(String),
    /// Bytes that are not text.
    Binary(Vec<u8>),
}

/// Why a job stopped early.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceError {
    /// The policy gate did not let it run.
    Refused(Refusal),
    /// Connecting or running failed.
    Database(DbError),
    /// The profile, tab, object or result does not exist.
    NotFound,
    /// The profile must be connected first.
    NotConnected,
    /// The user cancelled it.
    Cancelled,
    /// A connection URI makes no sense, and why.
    BadUri(String),
    /// One of the app's own files cannot be read or written, and why.
    Files(String),
    /// A bug in the app. The text holds no user data.
    Internal(String),
}

impl fmt::Debug for ServiceError {
    /// Leaves out texts that may quote the user's input (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => f.debug_tuple("Refused").field(refusal).finish(),
            Self::Database(error) => f.debug_tuple("Database").field(error).finish(),
            Self::NotFound => f.write_str("NotFound"),
            Self::NotConnected => f.write_str("NotConnected"),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::BadUri(_) => f.write_str("BadUri"),
            Self::Files(text) => f.debug_tuple("Files").field(text).finish(),
            Self::Internal(text) => f.debug_tuple("Internal").field(text).finish(),
        }
    }
}

impl fmt::Display for ServiceError {
    /// For the user, never for a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(Refusal::NotAllowed) => f.write_str("This is not allowed here."),
            Self::Refused(Refusal::ReadOnlyProfile(_)) => {
                f.write_str("This profile is read-only, and the statement may write.")
            }
            Self::Refused(Refusal::NeedsConfirmation) => {
                f.write_str("This changes every row of the table.")
            }
            Self::Database(error) => error.fmt(f),
            Self::NotFound => f.write_str("It does not exist, or no longer does."),
            Self::NotConnected => f.write_str("The profile is not connected."),
            Self::Cancelled => f.write_str("Cancelled."),
            Self::BadUri(text) | Self::Files(text) | Self::Internal(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for ServiceError {}

/// Why the policy gate said no.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Refusal {
    /// This kind of front end may not ask for it.
    NotAllowed,
    /// The profile is read-only and this is not certain to be a read.
    ReadOnlyProfile(StatementKind),
    /// It would change every row of a table. Ask, then send it again with
    /// `confirmed` set.
    NeedsConfirmation,
}
