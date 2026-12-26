use std::fmt;

use serde::{Deserialize, Serialize};

use crate::StatementFacts;

/// A statement whose plan the server can show without running it.
#[derive(Clone, PartialEq, Eq)]
pub struct Explainable {
    /// Where the statement itself begins, after an `EXPLAIN` in front of it.
    pub start: usize,
    /// What running the statement itself can do.
    pub facts: StatementFacts,
    /// Its main part is a query, whatever that query does.
    pub is_query: bool,
    /// The user has asked for a plan that leaves parameters open.
    pub generic: bool,
    /// It names a function or an assignment that the server could run while it
    /// plans, and that is not known to only read.
    pub may_run: bool,
    /// All that `may_run` is about are functions that are not known. The user may
    /// decide about these, if the server is kept from writing.
    pub only_unknown: bool,
    /// Every name in it, without quotes. Some may be words of the language.
    pub names: Vec<String>,
}

impl fmt::Debug for Explainable {
    /// Leaves out the names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Explainable").field("facts", &self.facts).finish_non_exhaustive()
    }
}

/// Why there is no plan for a statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NoPlan {
    /// Servers have no plans for this kind of statement.
    WrongKind,
    /// It cannot be told what the server would see: more than one statement, an
    /// open quote or a comment that only some servers run.
    Unclear,
    /// The server could run a function or an assignment while it plans.
    MayRun,
    /// This kind of database measures only queries.
    MeasuresQueries,
    /// There are several statements, and a plan is for one.
    Several,
    /// This kind of database shows no plans here.
    NotSupported,
}

impl fmt::Display for NoPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WrongKind => "There is no plan for this kind of statement.",
            Self::Unclear => {
                "It is not certain what the server would do with this text, so it was not sent."
            }
            Self::MayRun => {
                "The server could run a function or an assignment of this statement while it \
                 plans, and Raptor cannot be sure that this changes nothing. So it was not sent."
            }
            Self::MeasuresQueries => {
                "This server measures only queries. Explain shows the plan without running it."
            }
            Self::Several => "A plan is for one statement. Choose one.",
            Self::NotSupported => "Plans are not available for this kind of database.",
        })
    }
}
