use std::{fmt, path::PathBuf};

use raptor_catalog::ObjectName;
use raptor_db::{IntrospectScope, IntrospectStep, Limits};
use raptor_sql::{CompletionTrigger, Literal, Span};
use raptor_store::{Favorite, Profile, SecretKind};
use serde::{Deserialize, Serialize};

use crate::{Answer, CopyFormat, FileCommand, Find, KeyName, KeyWay, Secret, Selection, SortBy};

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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Who is asking.
    pub actor: Actor,
    /// What they want.
    pub command: Command,
    /// How much it may use.
    pub limits: Limits,
}

/// Everything a front end can ask for.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// Something around tabs, files and settings.
    File(FileCommand),
    /// List the saved profiles.
    ListProfiles,
    /// Save a profile, or replace the one with its id. Open sessions keep the
    /// old settings until the profile is disconnected.
    SaveProfile {
        /// The profile.
        profile: Box<Profile>,
        /// Secrets to save with it. The others stay as they are.
        secrets: Vec<(SecretKind, Secret)>,
    },
    /// Use a profile until the app closes, without writing it anywhere.
    UseProfile {
        /// The profile.
        profile: Box<Profile>,
        /// Its secrets. The user is asked for others.
        secrets: Vec<(SecretKind, Secret)>,
    },
    /// Disconnect a profile and delete it, with its secrets and cached schema.
    DeleteProfile {
        /// The profile to delete.
        profile: ProfileId,
    },
    /// Log in once with settings that may not be saved yet.
    TestConnection {
        /// The settings.
        profile: Box<Profile>,
        /// The secrets typed so far. Others are read from the Keychain.
        secrets: Vec<(SecretKind, Secret)>,
    },
    /// Fill in a profile from a connection URI.
    ReadUri {
        /// What to fill in. Settings that the URI does not name stay.
        profile: Box<Profile>,
        /// The URI. It may hold a password.
        uri: Secret,
    },
    /// Write a profile as a URI, without its password.
    WriteUri {
        /// The profile.
        profile: Box<Profile>,
    },
    /// List the hosts in the user's SSH config.
    ListSshHosts,
    /// Answer the question that a job has asked.
    Answer {
        /// The job that waits.
        job: JobId,
        /// What the user said.
        answer: Answer,
    },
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
    /// A tab needs this schema now. Loads it next, if it is not loaded yet.
    UseSchema {
        /// The profile.
        profile: ProfileId,
        /// The schema.
        schema: String,
    },
    /// The window has the focus again. Refreshes the schema if that has not
    /// happened lately.
    WindowFocused {
        /// The current tab's profile.
        profile: ProfileId,
        /// The current tab's schema.
        schema: String,
    },
    /// The Mac is about to sleep. Closes every tunnel (CON-4).
    Suspend,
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
    /// Find out what the name at the cursor stands for. The answer is `Defined`.
    Define {
        /// The profile whose schema to use, if the tab has one.
        profile: Option<ProfileId>,
        /// The tab's default schema.
        current_schema: Option<String>,
        /// The whole document.
        text: String,
        /// The cursor, as a byte offset into `text`.
        cursor: usize,
    },
    /// Read a whole document: its colors, statements and errors.
    Inspect {
        /// The profile whose schema to use, if the tab has one.
        profile: Option<ProfileId>,
        /// The tab's default schema.
        current_schema: Option<String>,
        /// The whole document.
        text: String,
        /// Returned with the result, so a late one can be dropped.
        document_version: u64,
    },
    /// The user accepted a suggestion. It ranks higher from now on.
    Accept {
        /// The profile it came from.
        profile: ProfileId,
        /// The suggestion's label.
        label: String,
    },
    /// Run statements in a tab's session, one after another until one fails. The
    /// session opens with the first. Nothing runs if the gate refuses any of them.
    Run {
        /// The tab to run them in.
        tab: TabId,
        /// The profile to connect it to.
        profile: ProfileId,
        /// The schema to run them in. `None` leaves it as it is.
        current_schema: Option<String>,
        /// The document.
        text: String,
        /// What of it to run.
        part: RunPart,
        /// The values for its placeholders, by the names that
        /// [`Refusal::NeedsValues`](crate::Refusal) gives them.
        values: Vec<(String, Literal)>,
        /// The exact texts of the statements, with their values, for which the user
        /// has accepted the warning in [`Refusal::NeedsConfirmation`](crate::Refusal).
        approved: Vec<String>,
    },
    /// Show the plan of one statement, in a tab's session. Without `measured`,
    /// nothing of the statement runs (EXP-4). An `EXPLAIN` in front of it does not
    /// count. The gate refuses with [`Refusal::NoPlan`](crate::Refusal) what cannot
    /// be explained.
    Explain {
        /// The tab.
        tab: TabId,
        /// The profile to connect it to.
        profile: ProfileId,
        /// The schema to plan it in. `None` leaves it as it is.
        current_schema: Option<String>,
        /// The document.
        text: String,
        /// Which statement of it.
        part: RunPart,
        /// As for [`Run`](Self::Run).
        values: Vec<(String, Literal)>,
        /// Really run the statement, to measure each step. The gate judges it like
        /// [`Run`](Self::Run) does (EXP-5).
        measured: bool,
        /// With `measured`, as for [`Run`](Self::Run). Without it, the exact text of
        /// the statement, with its values, if the user has accepted the warning in
        /// [`Refusal::MayRunFunctions`](crate::Refusal).
        approved: Vec<String>,
    },
    /// Read the row that a value points to, or the rows that point to its row, in
    /// the session of the tab that the result is from. A result comes as for
    /// [`Run`](Self::Run), and the others stay. If several keys fit, nothing is read,
    /// and the answer is `Keys`. If none does, it fails with
    /// [`NoKey`](crate::ServiceError).
    FollowKey {
        /// The result.
        result: ResultHandle,
        /// The row, as the server sent it.
        row: u64,
        /// The column of the value.
        column: usize,
        /// Which way.
        way: KeyWay,
        /// The key, if the user has chosen one.
        key: Option<KeyName>,
    },
    /// End a tab's session, and whatever runs in it. An open transaction is
    /// rolled back, so ask the user first.
    CloseSession {
        /// The tab.
        tab: TabId,
    },
    /// Stop a job. Does nothing if it has ended.
    Cancel {
        /// The job to stop.
        job: JobId,
    },
    /// List the statements that were run, latest first.
    ListHistory,
    /// Forget every statement that was run.
    ClearHistory,
    /// List the queries that the user keeps under a name.
    ListFavorites,
    /// Keep a query, or replace the one with its id.
    SaveFavorite {
        /// The query and its names.
        favorite: Box<Favorite>,
    },
    /// Forget one of them.
    DeleteFavorite {
        /// Its id.
        id: String,
    },
    /// Read rows from a stored result, as they are sorted and filtered now.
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
        /// Leave it alone if it is pinned. For making room for the next run (PIN-1).
        unless_pinned: bool,
    },
    /// Keep a result when its tab runs something else, or no longer. It counts
    /// toward the memory limit like any other (PIN-1).
    PinResult {
        /// The result.
        result: ResultHandle,
        /// Whether to keep it.
        pinned: bool,
    },
    /// Sort the rows that a result holds now, or go back to the server's order. The
    /// answer is `Arranged`.
    SortResult {
        /// The result.
        result: ResultHandle,
        /// What to sort by.
        by: Option<SortBy>,
    },
    /// Find values in the rows that a result holds, also in those that arrive
    /// later. The answer is `Searched`. A later search ends an earlier one.
    SearchResult {
        /// The result.
        result: ResultHandle,
        /// What to look for. `None` ends the search.
        find: Option<Find>,
    },
    /// Show only the rows with a value that matches, in the order that the result
    /// has. Nothing is moved or freed.
    FilterResult {
        /// The result.
        result: ResultHandle,
        /// What a row must have. `None` shows every row.
        find: Option<Find>,
    },
    /// Write rows as text, for the clipboard.
    CopyResult {
        /// The result.
        result: ResultHandle,
        /// What to copy. `None` is everything that is shown now.
        selection: Option<Selection>,
        /// How to write it.
        format: CopyFormat,
        /// Whether a line with the columns' names comes first. Only for tabs and
        /// CSV, because the other formats always have the names.
        names: bool,
    },
    /// Write the rows that a result shows to a file, with the same bytes as for the
    /// clipboard (OUT-1).
    ExportResult {
        /// The result.
        result: ResultHandle,
        /// Where to. An older file is replaced.
        path: PathBuf,
        /// The view that the user sees, as in [`Selection`]. `None` takes the one of
        /// now.
        view: Option<u64>,
        /// How to write them.
        format: CopyFormat,
        /// As for [`CopyResult`](Self::CopyResult).
        names: bool,
    },
}

/// What to run of a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunPart {
    /// The statement at this position, in bytes.
    At(usize),
    /// Exactly this text, whatever is around it.
    Selection(Span),
    /// Every statement.
    All,
}

impl fmt::Debug for Command {
    /// Only the name: the rest holds SQL, hosts and schema names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::File(_) => "File",
            Self::ListProfiles => "ListProfiles",
            Self::SaveProfile { .. } => "SaveProfile",
            Self::UseProfile { .. } => "UseProfile",
            Self::DeleteProfile { .. } => "DeleteProfile",
            Self::TestConnection { .. } => "TestConnection",
            Self::ReadUri { .. } => "ReadUri",
            Self::WriteUri { .. } => "WriteUri",
            Self::ListSshHosts => "ListSshHosts",
            Self::Answer { .. } => "Answer",
            Self::UseSchema { .. } => "UseSchema",
            Self::WindowFocused { .. } => "WindowFocused",
            Self::Suspend => "Suspend",
            Self::Accept { .. } => "Accept",
            Self::Connect { .. } => "Connect",
            Self::Disconnect { .. } => "Disconnect",
            Self::Refresh { .. } => "Refresh",
            Self::Describe { .. } => "Describe",
            Self::Complete { .. } => "Complete",
            Self::Define { .. } => "Define",
            Self::Inspect { .. } => "Inspect",
            Self::Run { .. } => "Run",
            Self::Explain { .. } => "Explain",
            Self::FollowKey { .. } => "FollowKey",
            Self::CloseSession { .. } => "CloseSession",
            Self::Cancel { .. } => "Cancel",
            Self::ListHistory => "ListHistory",
            Self::ClearHistory => "ClearHistory",
            Self::ListFavorites => "ListFavorites",
            Self::SaveFavorite { .. } => "SaveFavorite",
            Self::DeleteFavorite { .. } => "DeleteFavorite",
            Self::FetchRows { .. } => "FetchRows",
            Self::CloseResult { .. } => "CloseResult",
            Self::PinResult { .. } => "PinResult",
            Self::SortResult { .. } => "SortResult",
            Self::SearchResult { .. } => "SearchResult",
            Self::FilterResult { .. } => "FilterResult",
            Self::CopyResult { .. } => "CopyResult",
            Self::ExportResult { .. } => "ExportResult",
        })
    }
}
