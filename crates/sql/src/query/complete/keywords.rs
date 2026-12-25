//! Which keywords fit at each place, best first. The dialects fill in the words.

use super::super::parser::{BlockKind, Clause};

/// The words of a dialect.
pub(crate) struct Keywords {
    pub statements: &'static [&'static str],
    /// What the popup shows, and the text to insert, where `|` is the cursor.
    pub snippets: &'static [(&'static str, &'static str)],
    pub query_start: &'static [&'static str],
    pub main_statement: &'static [&'static str],
    pub insert_source: &'static [&'static str],
    pub joins: &'static [&'static str],
    /// What goes on with a value.
    pub operators: &'static [&'static str],
    /// What starts a value.
    pub values: &'static [&'static str],
    pub after_order: &'static [&'static str],
    pub after_group: &'static [&'static str],
    pub after_limit: &'static [&'static str],
    /// How to ask for fewer rows.
    pub limits: &'static [&'static str],
    /// After the values of an `INSERT`.
    pub after_insert: &'static [&'static str],
    /// At the end of every change.
    pub after_change: &'static [&'static str],
    /// `UPDATE` and `DELETE` have `ORDER BY` and `LIMIT`.
    pub limits_changes: bool,
    pub table_options: &'static [&'static str],
    /// What can follow `::`.
    pub types: &'static [&'static str],
    pub locks: &'static [&'static str],
    /// Where the parser cannot tell what fits, and in a statement too large to
    /// parse.
    pub anywhere: &'static [&'static str],
}

const SET_OPERATORS: &[&str] = &["UNION", "UNION ALL", "INTERSECT", "EXCEPT"];

impl Keywords {
    /// Where a value can stand.
    pub(in crate::query) fn before_value(
        &self,
        clause: Clause,
        first: bool,
        or_query: bool,
    ) -> Vec<&'static str> {
        let mut words = Vec::new();
        if or_query {
            words.push("SELECT");
        }
        match clause {
            Clause::Limit => return words,
            Clause::Select if first => words.push("DISTINCT"),
            Clause::Set | Clause::Values => words.push("DEFAULT"),
            _ => {}
        }
        words.extend(self.values);
        words
    }

    /// After a value: what continues it, then what can follow its clause.
    pub(in crate::query) fn after_value(
        &self,
        clause: Clause,
        block: Option<BlockKind>,
    ) -> Vec<&'static str> {
        let mut words = Vec::new();
        match clause {
            Clause::OrderBy => words.extend(self.after_order),
            Clause::Limit => {}
            Clause::Select => words.push("AS"),
            _ => {}
        }
        if clause != Clause::Limit {
            words.extend(self.operators);
            words.extend(["WHEN", "THEN", "ELSE", "END"]);
        }
        words.extend(self.after_clause(clause, block));
        words
    }

    /// What can follow a finished clause.
    pub(in crate::query) fn after_clause(
        &self,
        clause: Clause,
        block: Option<BlockKind>,
    ) -> Vec<&'static str> {
        let changes = matches!(block, Some(BlockKind::Update | BlockKind::Delete));
        let mut words: Vec<&str> = Vec::new();
        if matches!(clause, Clause::From | Clause::On { .. }) {
            words.extend(self.joins);
            if block == Some(BlockKind::Update) {
                words.push("SET");
            }
        }
        // From here on, each clause can be followed by those further down.
        let (group, having, window) = (&["GROUP BY"][..], &["HAVING"][..], &["WINDOW"][..]);
        let sorts: &[&str] = &["ORDER BY"];
        let rest: &[&[&str]] = match clause {
            Clause::Select => &[&["FROM", "WHERE"], group, having, sorts, self.limits],
            Clause::From | Clause::On { .. } | Clause::Set => {
                &[&["WHERE"], group, having, window, sorts, self.limits]
            }
            Clause::Where => &[group, having, window, sorts, self.limits],
            Clause::GroupBy => &[self.after_group, having, window, sorts, self.limits],
            Clause::Having => &[window, sorts, self.limits],
            Clause::Window => &[sorts, self.limits],
            Clause::OrderBy => &[self.limits],
            Clause::Limit => &[self.after_limit],
            Clause::Values => return [self.after_insert, self.after_change].concat(),
            Clause::Other => return words,
        };
        let only_queries = |word: &str| {
            ["GROUP BY", "HAVING", "WINDOW", "OFFSET"].contains(&word)
                || self.after_group.contains(&word)
                || (!self.limits_changes && (word == "ORDER BY" || self.limits.contains(&word)))
        };
        words.extend(rest.iter().copied().flatten().filter(|w| !(changes && only_queries(w))));
        if changes {
            words.extend(self.after_change);
        } else if block != Some(BlockKind::Insert) {
            if !matches!(clause, Clause::OrderBy | Clause::Limit) {
                words.extend(SET_OPERATORS);
            }
            if clause != Clause::Select {
                words.extend(self.locks);
            }
        }
        words
    }

    pub(in crate::query) fn after_table(
        &self,
        aliased: bool,
        awaits_condition: bool,
        block: Option<BlockKind>,
    ) -> Vec<&'static str> {
        let mut words = Vec::new();
        if awaits_condition {
            words.extend(["ON", "USING"]);
        }
        if block == Some(BlockKind::Update) {
            words.push("SET");
        }
        for word in self.after_clause(Clause::From, block) {
            if !words.contains(&word) {
                words.push(word);
            }
        }
        if !aliased {
            words.push("AS");
        }
        words.extend(self.table_options);
        words
    }

    pub(in crate::query) fn after_query(&self) -> Vec<&'static str> {
        [SET_OPERATORS, &["ORDER BY"], self.limits].concat()
    }
}
