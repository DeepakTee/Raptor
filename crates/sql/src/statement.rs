use serde::{Deserialize, Serialize};

use crate::Span;

/// Where one statement is in a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StatementSpan {
    /// What to send to the server: no delimiter, and no space or comment around it.
    pub text: Span,
    /// Everything from the end of the previous statement, up to and including the
    /// delimiter. Extents are in order and never overlap. Text after the last
    /// one holds no statement.
    pub extent: Span,
}

/// What running a statement can do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StatementKind {
    /// Only reads.
    Read,
    /// Changes data or anything outside this session, or might, such as calling
    /// a procedure, taking locks, writing a file or stopping another session.
    Write,
    /// Changes the structure of the database, its users or its server.
    Ddl,
    /// Changes only this session: its settings, default schema or transaction.
    Session,
    /// Not understood. Treat it as a write (API-2).
    #[default]
    Unknown,
}

impl StatementKind {
    /// The kind with more consequences.
    pub(crate) fn max_with(self, other: Self) -> Self {
        let rank = |kind| match kind {
            Self::Read => 0,
            Self::Session => 1,
            Self::Unknown => 2,
            Self::Write => 3,
            Self::Ddl => 4,
        };
        if rank(other) > rank(self) { other } else { self }
    }
}

/// What the safety checks need to know about a statement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StatementFacts {
    /// What running it can do.
    pub kind: StatementKind,
    /// An `UPDATE` or `DELETE` with neither `WHERE` nor `LIMIT`.
    pub affects_every_row: bool,
    /// It tries to change whether transactions may write.
    pub changes_transaction_mode: bool,
    /// What a row limit does to it.
    pub row_limit: RowLimit,
    /// It may leave something in the session that a new one would lack, such as
    /// a variable, a temporary table or a lock. Open transactions do not count.
    pub keeps_state: bool,
    /// It may change the default schema, or how the server reads SQL.
    pub changes_context: bool,
    /// It holds the password of an account, so nothing may keep its text.
    pub holds_password: bool,
    /// It asks how many rows the statement before it has changed, so nothing else
    /// may run between the two.
    pub asks_row_count: bool,
}

/// What a limit on the number of rows does to a statement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RowLimit {
    /// It cuts the result.
    Applies,
    /// It has a `LIMIT` of its own, or must not be stopped halfway. Everything
    /// that it returns counts.
    #[default]
    Own,
    /// It would change what the statement does, such as how much a
    /// `SELECT … INTO OUTFILE` writes, so none may be set.
    Harmful,
}

impl StatementFacts {
    /// Whether a read-only profile may run it (SEC-3).
    pub fn allowed_when_read_only(self) -> bool {
        matches!(self.kind, StatementKind::Read | StatementKind::Session)
            && !self.changes_transaction_mode
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_profiles_refuse_everything_uncertain() {
        let facts = |kind| StatementFacts { kind, ..StatementFacts::default() };
        assert!(facts(StatementKind::Read).allowed_when_read_only());
        assert!(facts(StatementKind::Session).allowed_when_read_only());
        for kind in [StatementKind::Write, StatementKind::Ddl, StatementKind::Unknown] {
            assert!(!facts(kind).allowed_when_read_only(), "{kind:?}");
        }
        let switch =
            StatementFacts { changes_transaction_mode: true, ..facts(StatementKind::Session) };
        assert!(!switch.allowed_when_read_only());
        assert!(!StatementFacts::default().allowed_when_read_only());
    }
}
