use std::{fmt, time::SystemTime};

use raptor_catalog::{CatalogVersion, ObjectDef};
use raptor_db::{ColumnMeta, DbError, Plan, RunSummary};
use raptor_sql::{
    CompletionList, Definition, Diagnostic, NoPlan, Span, StatementKind, StatementSpan, Token,
    ValueHint, ValueProblem,
};
use raptor_store::{Favorite, PastRun, Profile};
use serde::{Deserialize, Serialize};

use crate::{
    End, FavoriteProblem, FileEvent, JobId, KeyOffer, NoKey, ProfileId, Question, ResultHandle,
    Secret, TabId,
};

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
    /// The answer to `Define`. `None` if the name is not known, or if more than one
    /// thing fits.
    Defined(Option<Box<Definition>>),
    /// The answer to `Inspect`.
    Inspected(Box<Inspection>),
    /// The answer to `Describe`.
    Described(Box<ObjectDef>),
    /// A statement begins.
    StatementStarted {
        /// Where it is in the text of the command.
        span: Span,
        /// What was sent, if values were filled in.
        filled: Option<String>,
    },
    /// The plan of a statement, before the statement ends.
    Explained {
        /// Where it is in the text of the command.
        span: Span,
        /// The plan. `None` if the server's answer makes no sense here, which is no
        /// error (EXP-3).
        plan: Option<Plan>,
        /// What the server answered.
        text: String,
    },
    /// A statement has ended well.
    StatementFinished {
        /// Where it is in the text of the command.
        span: Span,
        /// How it ended.
        summary: RunSummary,
    },
    /// The server has not stopped a statement that was cancelled, and why. It
    /// goes on. `CloseSession` ends it on this side (RUN-6).
    NotStopped(DbError),
    /// The state of a tab's session has changed.
    SessionChanged {
        /// The tab.
        tab: TabId,
        /// The profile it is connected to.
        profile: ProfileId,
        /// The state.
        state: TabSession,
    },
    /// A tab's connection was lost while nothing ran, and there is a new one.
    Reconnected {
        /// The tab.
        tab: TabId,
    },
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
    /// A result set has ended.
    ResultEnded {
        /// The result.
        result: ResultHandle,
        /// How.
        end: End,
    },
    /// The answer to `FollowKey` if the user has to choose. Send it again with one
    /// of these.
    Keys(Vec<KeyOffer>),
    /// The structure of schemas is read first, which can take a while.
    ReadingStructure {
        /// How many.
        schemas: usize,
    },
    /// The answer to `ListHistory`, latest first.
    History(Vec<PastRun>),
    /// Every favorite query, now or after a change.
    Favorites(Vec<Favorite>),
    /// The answer to `CopyResult`.
    Copied(String),
    /// A result was written to a file.
    Exported {
        /// How many rows.
        rows: u64,
        /// How many rows the filter has left out.
        hidden: u64,
        /// The result holds all that the statement returns.
        complete: bool,
    },
    /// The answer to `SearchResult`.
    Searched {
        /// The result.
        result: ResultHandle,
        /// How many values match, in the rows that are shown.
        cells: u64,
        /// How many rows have them.
        rows: u64,
    },
    /// The answer to `SortResult` and `FilterResult`.
    Arranged {
        /// The result.
        result: ResultHandle,
        /// Names what is shown now. Positions of rows belong to it.
        view: u64,
        /// How many rows are shown.
        rows: u64,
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
        /// How the last statement ended, if the job ran any.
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
            Self::Defined(_) => f.write_str("Defined"),
            Self::Inspected(_) => f.write_str("Inspected"),
            Self::Described(_) => f.write_str("Described"),
            Self::StatementStarted { .. } => f.write_str("StatementStarted"),
            Self::Explained { .. } => f.write_str("Explained"),
            Self::StatementFinished { .. } => f.write_str("StatementFinished"),
            Self::NotStopped(_) => f.write_str("NotStopped"),
            Self::SessionChanged { .. } => f.write_str("SessionChanged"),
            Self::Reconnected { .. } => f.write_str("Reconnected"),
            Self::ResultEnded { .. } => f.write_str("ResultEnded"),
            Self::Keys(_) => f.write_str("Keys"),
            Self::ReadingStructure { .. } => f.write_str("ReadingStructure"),
            Self::History(_) => f.write_str("History"),
            Self::Favorites(_) => f.write_str("Favorites"),
            Self::Copied(_) => f.write_str("Copied"),
            Self::Exported { .. } => f.write_str("Exported"),
            Self::Searched { .. } => f.write_str("Searched"),
            Self::Arranged { .. } => f.write_str("Arranged"),
            Self::ResultStarted { .. } => f.write_str("ResultStarted"),
            Self::RowsStored { .. } => f.write_str("RowsStored"),
            Self::Rows { .. } => f.write_str("Rows"),
            Self::Finished { .. } => f.write_str("Finished"),
            Self::Failed(error) => f.debug_tuple("Failed").field(error).finish(),
        }
    }
}

/// The state of a tab's session.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabSession {
    /// There is a connection.
    pub open: bool,
    /// A transaction is open. Closing the session rolls it back.
    pub in_transaction: bool,
    /// The default schema. Statements such as `USE` change it.
    pub current_schema: Option<String>,
}

impl fmt::Debug for TabSession {
    /// Leaves out the schema's name (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut f = f.debug_struct("TabSession");
        f.field("open", &self.open).field("in_transaction", &self.in_transaction);
        f.finish_non_exhaustive()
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
    /// There is no statement to run at that place.
    NothingToRun,
    /// The rows were sorted or filtered since the positions in the command were
    /// taken, so these may mean other rows now.
    Rearranged,
    /// No foreign key can be followed from there, and why.
    NoKey(NoKey),
    /// The tab runs something already.
    Busy,
    /// The tab's connection was lost, and with it what the session held. There is
    /// a new one now. Nothing was run in it, because it might have relied on that
    /// (CON-9).
    SessionLost {
        /// A transaction was open. The server rolls it back.
        transaction: bool,
    },
    /// A statement changed how SQL is read, so the rest of the text means
    /// something else than before.
    MeaningChanged,
    /// A connection URI makes no sense, and why.
    BadUri(String),
    /// A favorite query cannot be kept like this.
    BadFavorite(FavoriteProblem),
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
            Self::NothingToRun => f.write_str("NothingToRun"),
            Self::Rearranged => f.write_str("Rearranged"),
            Self::NoKey(why) => f.debug_tuple("NoKey").field(why).finish(),
            Self::Busy => f.write_str("Busy"),
            Self::SessionLost { .. } => f.write_str("SessionLost"),
            Self::MeaningChanged => f.write_str("MeaningChanged"),
            Self::BadUri(_) => f.write_str("BadUri"),
            Self::BadFavorite(problem) => f.debug_tuple("BadFavorite").field(problem).finish(),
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
            Self::Refused(Refusal::ReadOnlyProfile { .. }) => {
                f.write_str("This profile is read-only, and the statement may write.")
            }
            Self::Refused(Refusal::NeedsConfirmation { .. }) => {
                f.write_str("This changes every row of the table.")
            }
            Self::Refused(Refusal::MayRunFunctions { .. }) => {
                f.write_str("The server may run a function while it plans this statement.")
            }
            Self::Refused(Refusal::NeedsValues { values }) => {
                let names: Vec<_> = values.iter().map(|value| &*value.name).collect();
                write!(f, "Values are missing for {}.", names.join(", "))
            }
            Self::Refused(Refusal::BadValue { name, problem }) => write!(f, "{name}: {problem}"),
            Self::Refused(Refusal::NoPlan { why, .. }) => why.fmt(f),
            Self::Refused(Refusal::OpenTransaction) => {
                f.write_str("The tab has an open transaction on another connection.")
            }
            Self::Database(error) => error.fmt(f),
            Self::NotFound => f.write_str("It does not exist, or no longer does."),
            Self::Rearranged => f.write_str(
                "The rows were sorted or filtered just now, so nothing was written. Try again.",
            ),
            Self::NotConnected => f.write_str("The profile is not connected."),
            Self::Cancelled => f.write_str("Cancelled."),
            Self::NothingToRun => f.write_str("There is no statement here."),
            Self::NoKey(why) => why.fmt(f),
            Self::Busy => f.write_str("The tab is still running something."),
            Self::SessionLost { transaction } => {
                let more = if *transaction { "The open transaction was rolled back. " } else { "" };
                write!(
                    f,
                    "The connection was lost. {more}Temporary tables and session variables are \
                     gone. There is a new connection now, and nothing was run in it."
                )
            }
            Self::MeaningChanged => f.write_str(
                "A statement has changed how SQL is read. Run the rest of the text separately.",
            ),
            Self::BadFavorite(problem) => problem.fmt(f),
            Self::BadUri(text) | Self::Files(text) | Self::Internal(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for ServiceError {}

/// A value that statements wait for.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NeededValue {
    /// `:name` or `$1` as it is written, or `?1`, `?2` and so on: each `?` has a
    /// value of its own.
    pub name: String,
    /// Where it is in the text of the command.
    pub places: Vec<Span>,
    /// What fits there.
    pub hint: ValueHint,
}

impl fmt::Debug for NeededValue {
    /// Leaves out the name, which comes from the user's SQL (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NeededValue").field("places", &self.places).finish_non_exhaustive()
    }
}

/// Why the policy gate said no.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Refusal {
    /// This kind of front end may not ask for it.
    NotAllowed,
    /// The profile is read-only and this is not certain to be a read.
    ReadOnlyProfile {
        /// What the statement seems to do.
        kind: StatementKind,
        /// Where it is in the text of the command.
        span: Span,
    },
    /// These statements would change every row of a table. Ask, then send the
    /// command again with their texts in `approved`.
    NeedsConfirmation {
        /// Where they are in the text of the command.
        spans: Vec<Span>,
        /// What would run, with the values filled in.
        texts: Vec<String>,
    },
    /// The server could run functions that are not known while it plans this
    /// statement, although it cannot change a table. Ask, then send the same
    /// `Explain` again with the text in `approved`.
    MayRunFunctions {
        /// Where the statement is in the text of the command.
        span: Span,
        /// The statement, with the values filled in.
        text: String,
    },
    /// Statements have placeholders. Ask, then send the command again with a value
    /// for each name (PAR-6).
    NeedsValues {
        /// All that are needed, in the order of the text.
        values: Vec<NeededValue>,
    },
    /// A value does not fit.
    BadValue {
        /// The name of its placeholder.
        name: String,
        /// Why.
        problem: ValueProblem,
    },
    /// There is no plan for it.
    NoPlan {
        /// Why.
        why: NoPlan,
        /// Where it is in the text of the command.
        span: Span,
    },
    /// The tab has an open transaction on another profile. Ask, then close its
    /// session.
    OpenTransaction,
}

impl fmt::Debug for Refusal {
    /// Leaves out names and SQL (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAllowed => f.write_str("NotAllowed"),
            Self::ReadOnlyProfile { kind, span } => {
                f.debug_struct("ReadOnlyProfile").field("kind", kind).field("span", span).finish()
            }
            Self::NeedsConfirmation { spans, .. } => {
                f.debug_struct("NeedsConfirmation").field("spans", spans).finish_non_exhaustive()
            }
            Self::MayRunFunctions { span, .. } => {
                f.debug_struct("MayRunFunctions").field("span", span).finish_non_exhaustive()
            }
            Self::NeedsValues { values } => {
                f.debug_struct("NeedsValues").field("values", values).finish()
            }
            Self::BadValue { problem, .. } => {
                f.debug_struct("BadValue").field("problem", problem).finish_non_exhaustive()
            }
            Self::NoPlan { why, span } => {
                f.debug_struct("NoPlan").field("why", why).field("span", span).finish()
            }
            Self::OpenTransaction => f.write_str("OpenTransaction"),
        }
    }
}
