//! Everything around queries: which statement it is, and those that change data.

use super::{
    BlockId, BlockKind, Clause, ColumnName, Origin, Parser, Position, Source, Sources, TableUse,
    View, expression::Place,
};

/// Words in a stored program that a statement can follow.
const BEFORE_STATEMENT: &[&str] = &["BEGIN", "THEN", "ELSE", "DO", "ROW", "LOOP", "REPEAT"];

const CHANGES: &[&str] = &["INSERT", "REPLACE", "UPDATE", "DELETE", "CALL", "SET"];

impl<'a> Parser<'a> {
    pub(super) fn statements(&mut self) {
        while self.at < self.tokens.len() {
            let before = self.at;
            self.env = super::Env::default();
            self.statement();
            self.env = super::Env::default();
            if self.at == before && !self.accept_symbol(";") {
                self.gap();
            }
        }
    }

    fn statement(&mut self) {
        if self.accept_cursor(Position::StatementStart) {
            return;
        }
        if self.is_word(self.at, &["WITH"]) {
            self.with_clause();
        }
        if self.is_postgres() && self.is_change(self.at) {
            self.change();
        } else if self.is_symbol(self.at, "(")
            || self.is_word(self.at, &["SELECT", "TABLE", "VALUES"])
        {
            self.query_body(None);
        } else if self.is_postgres() && self.postgres_statement() {
            // It has been read.
        } else if self.accept_word(&["INSERT", "REPLACE"]) {
            self.insert();
        } else if self.accept_word(&["UPDATE"]) {
            self.update();
        } else if self.accept_word(&["DELETE"]) {
            self.delete();
        } else if self.accept_word(&["EXPLAIN", "DESCRIBE", "DESC"]) {
            self.explain();
        } else if self.accept_word(&["CALL"]) {
            if self.is_name(self.at) {
                let dotted = self.dotted();
                self.note_dotted(Position::Routine, &dotted);
            }
            if self.is_symbol(self.at, "(") {
                self.expression(&Place::new(Clause::Other));
            }
        } else if self.accept_word(&["DO", "SET"]) {
            self.expressions(Clause::Other);
        } else if self.accept_word(&["USE"]) {
            self.accept_cursor(Position::Schema);
        } else if self.accept_word(&["TRUNCATE"]) {
            self.accept_word(&["TABLE"]);
            self.targets();
        } else {
            self.other();
        }
    }

    /// Whether a statement that changes rows starts here.
    pub(super) fn is_change(&self, at: usize) -> bool {
        self.is_word(at, &["INSERT", "UPDATE", "DELETE", "MERGE"])
    }

    /// Reads a statement of PostgreSQL that changes rows.
    pub(super) fn change(&mut self) -> Option<BlockId> {
        let at = self.at;
        self.at += 1;
        if self.is_word(at, &["INSERT"]) {
            return Some(self.insert());
        }
        let kind =
            if self.is_word(at, &["DELETE"]) { BlockKind::Delete } else { BlockKind::Update };
        let block = self.new_block(kind, None);
        if kind == BlockKind::Delete && self.accept_cursor(Position::DeleteTarget) {
            return Some(block);
        }
        self.accept_word(&["FROM", "INTO"]);
        self.seeing(block, Sources::ALL, |p| {
            p.tables(block, TableUse::Target, false);
            if p.is_word(at, &["MERGE"]) {
                p.merge_rows(block);
            } else {
                if p.accept_word(&["SET"]) {
                    p.assignments();
                }
                if p.accept_word(&["USING"]) {
                    p.tables(block, TableUse::From, false);
                }
                p.clauses(block, false);
            }
            p.returning(block);
        });
        Some(block)
    }

    /// Reads a `MERGE` from `USING` on.
    fn merge_rows(&mut self, block: BlockId) {
        let place = |clause| Place { function: Some("MERGE".into()), ..Place::new(clause) };
        if self.accept_word(&["USING"]) {
            self.factor(block, TableUse::From);
            self.accept_cursor(Position::AfterTable { aliased: false, awaits_condition: true });
        }
        if self.accept_word(&["ON"]) {
            self.expression(&place(Clause::On { right: 1 }));
        }
        while self.accept_word(&["WHEN"]) {
            self.skip_words(&["NOT", "MATCHED", "BY", "SOURCE", "TARGET"]);
            if self.accept_word(&["AND"]) {
                self.expression(&place(Clause::Where));
            }
            self.accept_word(&["THEN"]);
            if self.accept_word(&["UPDATE"]) {
                self.accept_word(&["SET"]);
                self.assignments();
            } else if self.accept_word(&["INSERT"]) {
                let listed = self.name_list(&Position::AssignedColumn);
                self.block(block).listed.extend(listed);
                if self.accept_word(&["OVERRIDING"]) {
                    self.skip_words(&["SYSTEM", "USER", "VALUE"]);
                }
                self.skip_words(&["DEFAULT", "VALUES"]);
                if self.is_symbol(self.at, "(") {
                    self.parenthesized(&Place::new(Clause::Set), Some(String::new()), None);
                }
            } else {
                self.skip_words(&["DELETE", "DO", "NOTHING"]);
            }
        }
    }

    /// Statements that MySQL has not, or that mean something else there.
    fn postgres_statement(&mut self) -> bool {
        if self.accept_word(&["EXPLAIN"]) {
            if self.is_symbol(self.at, "(") && !self.starts_query(self.at + 1) {
                self.skip_parentheses();
            }
            self.skip_words(&["ANALYZE", "ANALYSE", "VERBOSE"]);
            // What it explains is read as the next statement.
            self.accept_cursor(Position::MainStatement);
        } else if self.accept_word(&["ANALYZE", "ANALYSE", "CLUSTER", "COPY", "VACUUM"]) {
            self.skip_words(&["ANALYZE", "FREEZE", "FULL", "VERBOSE"]);
            if !self.starts_query(self.at + 1) {
                self.skip_parentheses();
                self.targets();
            }
            self.other();
        } else if self.is_word(self.at, &["DO", "SET", "SHOW", "USE", "REPLACE"]) {
            self.other();
        } else {
            return false;
        }
        true
    }

    /// Reads a statement with no rules of its own, up to a query inside it.
    fn other(&mut self) {
        let creates = self.is_word(self.at, &["CREATE"]);
        // The rest of these mention SELECT without meaning a query.
        let holds_query = !self.is_word(self.at, &["GRANT", "REVOKE", "SHOW", "HELP"]);
        let start = self.at;
        while self.at < self.tokens.len() && !self.is_symbol(self.at, ";") {
            let at = self.at;
            if at > start && holds_query {
                let cte = self.is_word(at, &["WITH"])
                    && (self.is_word(at + 1, &["RECURSIVE"])
                        || self.is_word(at + 2, &["AS"])
                        || self.is_symbol(at + 2, "("));
                let starts = self.is_word(at - 1, BEFORE_STATEMENT);
                if cte
                    || self.is_word(at, &["SELECT"])
                    || (self.is_symbol(at, "(") && self.starts_query(at + 1))
                    || (starts && self.is_word(at, CHANGES))
                {
                    return;
                }
                if starts && self.accept_cursor(Position::StatementStart) {
                    return;
                }
            }
            self.at += 1;
            if at < start + 4 && self.is_word(at, &["TABLE", "TABLES", "VIEW"]) {
                self.skip_words(&["IF", "NOT", "EXISTS"]);
                if creates {
                    self.accept_cursor(Position::NewName);
                } else {
                    self.targets();
                }
            }
        }
    }

    /// Reads names of existing tables.
    fn targets(&mut self) {
        while self.is_name(self.at) {
            let dotted = self.dotted();
            let position = Position::Table { usage: TableUse::Target, or_query: false };
            self.note_dotted(position, &dotted);
            if !self.accept_symbol(",") {
                return;
            }
        }
    }

    fn explain(&mut self) {
        self.skip_words(&["ANALYZE", "EXTENDED", "PARTITIONS"]);
        if self.accept_word(&["FORMAT"]) {
            self.accept_symbol("=");
            if !self.is_cursor(self.at) {
                self.at += 1;
            }
        }
        // What it explains is read as the next statement.
        if self.is_name(self.at) {
            let dotted = self.dotted();
            let position = Position::Table { usage: TableUse::Target, or_query: true };
            self.note_dotted(position, &dotted);
        }
    }

    fn insert(&mut self) -> BlockId {
        let block = self.new_block(BlockKind::Insert, None);
        self.skip_words(&["LOW_PRIORITY", "DELAYED", "HIGH_PRIORITY", "IGNORE", "INTO"]);
        self.seeing(block, Sources::ALL, |p| p.insert_into(block));
        block
    }

    fn insert_into(&mut self, block: BlockId) {
        if self.is_name(self.at) {
            let dotted = self.dotted();
            let position = Position::Table { usage: TableUse::Target, or_query: false };
            self.note_dotted(position, &dotted);
            if dotted.cursor.is_none() {
                let mut target = plain(Origin::Table(dotted.names));
                if self.is_postgres() && self.is_word(self.at, &["AS"]) {
                    target.alias = self.alias();
                }
                self.add_source(block, target);
            }
        }
        if self.accept_word(&["PARTITION"]) {
            self.skip_parentheses();
        }
        if self.is_symbol(self.at, "(") && !self.starts_query(self.at + 1) {
            let listed = self.name_list(&Position::InsertColumn);
            self.block(block).listed = listed;
        }
        self.accept_cursor(Position::InsertSource);
        if self.is_postgres() {
            if self.accept_word(&["OVERRIDING"]) {
                self.skip_words(&["SYSTEM", "USER", "VALUE"]);
            }
            if self.is_word(self.at, &["DEFAULT"]) {
                self.skip_words(&["DEFAULT", "VALUES"]);
            }
        }

        if self.accept_word(&["VALUES", "VALUE"]) {
            loop {
                self.accept_word(&["ROW"]);
                if self.is_symbol(self.at, "(") {
                    self.parenthesized(&Place::new(Clause::Values), None, None);
                } else {
                    self.accept_cursor(Position::Unknown); // a parenthesis
                }
                if !self.accept_symbol(",") {
                    break;
                }
            }
        } else if self.accept_word(&["SET"]) {
            self.assignments();
        } else if self.is_symbol(self.at, "(")
            || self.is_word(self.at, &["SELECT", "WITH", "TABLE"])
        {
            let query = self.query(None);
            // ON DUPLICATE KEY UPDATE can refer to the query's tables.
            let selected = self.tree.first_block(query);
            let sees = Sources::ALL;
            self.block(block).outer = selected.map(|block| View { block, sees });
        }
        if self.is_postgres() {
            return self.after_insert(block);
        }
        if let Some(alias) = self.alias() {
            let mut source = plain(Origin::NewRow);
            source.alias = Some(alias);
            source.columns = self.name_list(&Position::NewName);
            self.add_source(block, source);
        }
        self.accept_cursor(Position::AfterItem(Clause::Values));
        if self.on_duplicate() {
            self.skip_words(&["ON", "DUPLICATE", "KEY"]);
            if self.accept_word(&["UPDATE"]) {
                self.assignments();
            } else {
                self.accept_cursor(Position::Unknown);
            }
        }
    }

    /// Reads `ON CONFLICT …` and `RETURNING …`.
    fn after_insert(&mut self, block: BlockId) {
        self.accept_cursor(Position::AfterItem(Clause::Values));
        // Not the tables of the query that it took the rows from.
        self.block(block).outer = None;
        let target = Sources { from: 0, to: 1 };
        if self.on_duplicate() {
            self.skip_words(&["ON", "CONFLICT"]);
            if self.is_symbol(self.at, "(") {
                self.seeing(block, target, |p| {
                    p.parenthesized(&Place::new(Clause::Where), Some(String::new()), None);
                    if p.accept_word(&["WHERE"]) {
                        let place =
                            Place { function: Some("DO".into()), ..Place::new(Clause::Where) };
                        p.expression(&place);
                    }
                });
            } else if self.accept_word(&["ON"]) {
                self.at = (self.at + 2).min(self.tokens.len()); // CONSTRAINT name
            }
            self.accept_word(&["DO"]);
            if self.accept_word(&["UPDATE"]) {
                self.accept_word(&["SET"]);
                let span = self.tokens[self.at - 1].span;
                let mut excluded = plain(Origin::Excluded);
                excluded.alias = Some(super::Name { text: "excluded".into(), span });
                self.add_source(block, excluded);
                self.assignments();
                if self.accept_word(&["WHERE"]) {
                    self.expression(&Place::new(Clause::Where));
                }
            } else {
                self.accept_word(&["NOTHING"]);
                self.accept_cursor(Position::Unknown);
            }
        }
        self.seeing(block, target, |p| p.returning(block));
    }

    fn update(&mut self) {
        let block = self.new_block(BlockKind::Update, None);
        self.skip_words(&["LOW_PRIORITY", "IGNORE"]);
        self.seeing(block, Sources::ALL, |p| {
            p.tables(block, TableUse::Target, false);
            if p.accept_word(&["SET"]) {
                p.assignments();
            }
            p.clauses(block, false);
        });
    }

    fn delete(&mut self) {
        let block = self.new_block(BlockKind::Delete, None);
        self.skip_words(&["LOW_PRIORITY", "QUICK", "IGNORE"]);
        self.seeing(block, Sources::ALL, |p| {
            if p.accept_word(&["FROM"]) {
                p.tables(block, TableUse::Target, false);
                if p.accept_word(&["USING"]) {
                    // What was read are aliases of the tables that follow.
                    p.block(block).sources.clear();
                    p.block(block).merges.clear();
                    p.tree
                        .steps
                        .retain(|step| !matches!(step, super::Step::Source(of, _) if *of == block));
                    p.tables(block, TableUse::From, false);
                }
            } else {
                while p.is_name(p.at) {
                    let dotted = p.dotted();
                    p.note_dotted(Position::DeleteTarget, &dotted);
                    if p.accept_symbol(".") {
                        p.accept_symbol("*");
                    }
                    if !p.accept_symbol(",") {
                        break;
                    }
                }
                p.accept_cursor(Position::DeleteTarget);
            }
            p.clauses(block, false);
        });
    }

    /// Reads `a = 1, b = 2`.
    fn assignments(&mut self) {
        loop {
            let mut target = None;
            if self.is_postgres() && self.is_symbol(self.at, "(") {
                self.name_list(&Position::AssignedColumn);
            } else if self.is_name(self.at) {
                let dotted = self.dotted();
                self.note_dotted(Position::AssignedColumn, &dotted);
                if dotted.cursor.is_none() {
                    let (names, env) = (dotted.names.clone(), self.env);
                    self.tree.names.push(ColumnName { names, env, clause: Clause::Set });
                }
                target = Some(dotted.names);
            }
            if self.is_postgres() && self.is_symbol(self.at, "[") {
                self.skip_index();
            }
            if self.accept_symbol("=") || self.accept_symbol(":=") {
                self.expression(&Place { compared: target, ..Place::new(Clause::Set) });
            } else {
                self.accept_cursor(Position::Unknown);
            }
            while !self.is_end(self.at) && !self.is_symbol(self.at, ",") {
                self.gap();
            }
            if !self.accept_symbol(",") {
                return;
            }
        }
    }

    /// Skips the `[1]` of an element that is assigned to.
    fn skip_index(&mut self) {
        while !self.is_end(self.at) && !self.is_symbol(self.at, "=") {
            self.at += 1;
        }
        self.accept_symbol("]");
    }
}

fn plain<'a>(origin: Origin<'a>) -> Source<'a> {
    Source { origin, alias: None, columns: Vec::new(), ctes: None }
}
