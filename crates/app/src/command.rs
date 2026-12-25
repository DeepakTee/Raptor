use std::fmt;

use raptor_catalog::ObjectName;
use raptor_db::{IntrospectScope, IntrospectStep, Limits};
use raptor_sql::CompletionTrigger;
use serde::{Deserialize, Serialize};

/// Who is asking. The policy gate reads this (MCP-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Actor {
    /// A person using the window.
    User,
    /// The command-line tool.
    Cli,
}

/// Names a saved connection profile.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProfileId(pub String);

/// Names a tab, which has a database session of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TabId(pub u64);

/// Names the work done for one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct JobId(pub u64);

/// Names a stored result, whichever tab it came from (API-5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ResultHandle(pub u64);

/// One thing a front end asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// Who is asking.
    pub actor: Actor,
    /// What they want.
    pub command: Command,
    /// How much it may use.
    pub limits: Limits,
}

/// Everything a front end can ask for.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// Connect a profile and load its schema.
    Connect {
        /// The profile to connect.
        profile: ProfileId,
    },
    /// Close all of a profile's sessions.
    Disconnect {
        /// The profile to disconnect.
        profile: ProfileId,
    },
    /// Read part of the schema again.
    Refresh {
        /// The profile to refresh.
        profile: ProfileId,
        /// Which details.
        step: IntrospectStep,
        /// How much.
        scope: IntrospectScope,
    },
    /// Everything the catalog knows about one object.
    Describe {
        /// The profile to look in.
        profile: ProfileId,
        /// The schema that holds it.
        schema: String,
        /// The object.
        object: ObjectName,
    },
    /// Suggest what to write at the cursor.
    Complete {
        /// The profile whose schema to use, if the tab has one.
        profile: Option<ProfileId>,
        /// The tab's default schema.
        current_schema: Option<String>,
        /// The whole document.
        text: String,
        /// The cursor, as a byte offset into `text`.
        cursor: usize,
        /// Returned with the result, so a late one can be dropped.
        document_version: u64,
        /// Why completion was asked for.
        trigger: CompletionTrigger,
    },
    /// Run one statement in a tab's session.
    RunStatement {
        /// The tab to run it in.
        tab: TabId,
        /// The profile to connect it to.
        profile: ProfileId,
        /// The statement.
        text: String,
        /// The user has seen and accepted the warning in
        /// [`Refusal::NeedsConfirmation`](crate::Refusal::NeedsConfirmation).
        confirmed: bool,
    },
    /// Stop a job. Does nothing if it has ended.
    Cancel {
        /// The job to stop.
        job: JobId,
    },
    /// Read rows from a stored result.
    FetchRows {
        /// The result.
        result: ResultHandle,
        /// The first row, counted from zero.
        start: u64,
        /// How many rows.
        count: u64,
    },
    /// Free a stored result.
    CloseResult {
        /// The result.
        result: ResultHandle,
    },
}

impl fmt::Debug for Command {
    /// Only the name: the rest holds SQL, hosts and schema names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Connect { .. } => "Connect",
            Self::Disconnect { .. } => "Disconnect",
            Self::Refresh { .. } => "Refresh",
            Self::Describe { .. } => "Describe",
            Self::Complete { .. } => "Complete",
            Self::RunStatement { .. } => "RunStatement",
            Self::Cancel { .. } => "Cancel",
            Self::FetchRows { .. } => "FetchRows",
            Self::CloseResult { .. } => "CloseResult",
        })
    }
}
