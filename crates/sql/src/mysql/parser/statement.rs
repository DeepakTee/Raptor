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
        if self.is_symbol(self.at, "(") || self.is_word(self.at, &["SELECT", "TABLE", "VALUES"]) {
            self.query_body(None);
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

    fn insert(&mut self) {
        let block = self.new_block(BlockKind::Insert, None);
        self.skip_words(&["LOW_PRIORITY", "DELAYED", "HIGH_PRIORITY", "IGNORE", "INTO"]);
        self.seeing(block, Sources::ALL, |p| p.insert_into(block));
    }

    fn insert_into(&mut self, block: BlockId) {
        if self.is_name(self.at) {
            let dotted = self.dotted();
            let position = Position::Table { usage: TableUse::Target, or_query: false };
            self.note_dotted(position, &dotted);
            if dotted.cursor.is_none() {
                self.add_source(block, plain(Origin::Table(dotted.names)));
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
            if self.is_name(self.at) {
                let dotted = self.dotted();
                self.note_dotted(Position::AssignedColumn, &dotted);
                if dotted.cursor.is_none() {
                    let (names, env) = (dotted.names.clone(), self.env);
                    self.tree.names.push(ColumnName { names, env, clause: Clause::Set });
                }
                target = Some(dotted.names);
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
}

fn plain<'a>(origin: Origin<'a>) -> Source<'a> {
    Source { origin, alias: None, columns: Vec::new(), ctes: None }
}
