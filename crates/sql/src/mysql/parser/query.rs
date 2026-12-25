//! Queries: CTEs, unions, select lists, joins and clauses.

use super::{
    BlockId, BlockKind, Clause, Cte, Dotted, Item, Merge, Name, Origin, Parser, Position, Query,
    QueryId, SET_OPERATORS, Source, Sources, Step, TableUse, Term, TokenKind, View,
    expression::Place, input::unquote,
};

const SELECT_OPTIONS: &[&str] = &[
    "ALL",
    "DISTINCT",
    "DISTINCTROW",
    "HIGH_PRIORITY",
    "SQL_BIG_RESULT",
    "SQL_BUFFER_RESULT",
    "SQL_CALC_FOUND_ROWS",
    "SQL_NO_CACHE",
    "SQL_SMALL_RESULT",
    "STRAIGHT_JOIN",
];

const JOIN_WORDS: &[&str] =
    &["CROSS", "INNER", "JOIN", "LEFT", "NATURAL", "OUTER", "RIGHT", "STRAIGHT_JOIN"];

impl<'a> Parser<'a> {
    /// Reads a query. `outer` is what a correlated one can refer to.
    pub(super) fn query(&mut self, outer: Option<View>) -> QueryId {
        let saved = self.env;
        self.env.view = outer;
        self.with_clause();
        let query = self.query_body(outer);
        self.env = saved;
        query
    }

    /// Reads `WITH …` if it is next. Its CTEs stay visible until the caller
    /// restores `env`.
    pub(super) fn with_clause(&mut self) {
        self.accept_cursor(Position::QueryStart);
        if !self.accept_word(&["WITH"]) {
            return;
        }
        let recursive = self.accept_word(&["RECURSIVE"]);
        loop {
            if self.is_cursor(self.at) {
                self.note(Position::NewName, &[]);
            }
            if !self.is_name(self.at) {
                return;
            }
            let name = self.name(self.at);
            self.at += 1;
            let columns = self.name_list(&Position::NewName);
            let before = self.env.ctes;
            self.tree.ctes.push(Cte { name, columns, query: None, before });
            let cte = self.tree.ctes.len() - 1;
            self.accept_word(&["AS"]);
            if recursive {
                self.env.ctes = Some(cte);
            }
            if self.is_symbol(self.at, "(") {
                let open = self.at;
                self.at += 1;
                self.cte_query(cte);
                self.leave_query(open);
            } else {
                self.accept_cursor(Position::Unknown); // AS or a parenthesis
            }
            self.env.ctes = Some(cte);
            if !self.accept_symbol(",") {
                break;
            }
        }
        self.accept_cursor(Position::MainStatement);
    }

    fn cte_query(&mut self, cte: usize) {
        let (saved, outer) = (self.env, self.env.view);
        self.with_clause();
        // A recursive one refers to its first select, so set this first.
        self.tree.ctes[cte].query = Some(self.tree.queries.len());
        self.query_body(outer);
        self.env = saved;
    }

    /// Reads the selects of a query and what follows the last.
    pub(super) fn query_body(&mut self, outer: Option<View>) -> QueryId {
        self.tree.queries.push(Query::default());
        let query = self.tree.queries.len() - 1;
        self.env.view = outer;
        let mut in_union = false;
        let mut bare = false;
        loop {
            self.accept_cursor(Position::QueryStart);
            if self.is_symbol(self.at, "(") {
                let open = self.at;
                self.at += 1;
                let saved = self.env;
                let inner = self.query(outer);
                self.env = saved;
                self.tree.queries[query].first.get_or_insert(Term::Query(inner));
                self.leave_query(open);
                self.accept_cursor(Position::AfterQuery);
                bare = false;
            } else if self.is_word(self.at, &["SELECT", "TABLE", "VALUES"]) {
                self.select(query, outer, in_union);
                bare = true;
            } else {
                break;
            }
            if !self.accept_word(SET_OPERATORS) {
                break;
            }
            self.skip_words(&["ALL", "DISTINCT"]);
            in_union = true;
        }
        if (in_union || !bare) && self.is_word(self.at, &["ORDER", "LIMIT", "INTO", "FOR", "LOCK"])
        {
            let tail = self.new_block(BlockKind::Tail(query), outer);
            self.seeing(tail, Sources::ALL, |p| p.clauses(tail, false));
        }
        query
    }

    /// Reads one `SELECT`, `TABLE` or `VALUES`.
    fn select(&mut self, query: QueryId, outer: Option<View>, in_union: bool) {
        let block = self.new_block(BlockKind::Select, outer);
        self.tree.queries[query].first.get_or_insert(Term::Block(block));
        self.seeing(block, Sources::ALL, |p| {
            if p.accept_word(&["SELECT"]) {
                p.skip_words(SELECT_OPTIONS);
                let mut first = true;
                loop {
                    p.item(block, first);
                    first = false;
                    // Something unexpected after an entry.
                    while !p.is_end(p.at) && !p.is_symbol(p.at, ",") {
                        if !p.accept_cursor(Position::AfterItem(Clause::Select)) {
                            p.gap();
                        }
                    }
                    if !p.accept_symbol(",") {
                        break;
                    }
                }
            } else if p.accept_word(&["TABLE"]) {
                p.block(block).items.push(Item::Star(Vec::new()));
                p.factor(block, TableUse::From);
            } else {
                p.at += 1;
                p.rows(block);
            }
            p.clauses(block, in_union);
        });
        self.tree.steps.push(Step::Output(block));
    }

    /// Reads `ROW(…), ROW(…)`, whose columns are called `column_0` and so on.
    fn rows(&mut self, block: BlockId) {
        let mut first = true;
        loop {
            self.accept_cursor(Position::Unknown); // ROW
            if !self.accept_word(&["ROW"]) {
                break;
            }
            self.accept_symbol("(");
            let mut count = 0;
            loop {
                self.expression(&Place { first: count == 0, ..Place::new(Clause::Values) });
                if first {
                    let name = format!("column_{count}").into();
                    let item = Item::Value { name, aliased: false, column: None };
                    self.block(block).items.push(item);
                }
                count += 1;
                if !self.accept_symbol(",") {
                    break;
                }
            }
            self.accept_symbol(")");
            first = false;
            if !self.accept_symbol(",") {
                break;
            }
        }
    }

    /// Reads an entry of a select list.
    fn item(&mut self, block: BlockId, first: bool) {
        if self.star_item(block, first) {
            return;
        }
        let start = self.at;
        let place = Place { item: true, first, ..Place::new(Clause::Select) };
        let column = self.expression(&place);
        self.finish_item(block, start, column);
    }

    /// Reads `*` or `t.*` if it is next.
    #[inline(never)]
    fn star_item(&mut self, block: BlockId, first: bool) -> bool {
        let start = self.at;
        let mut end = start;
        while end < start + 4 && self.is_name(end) && self.is_symbol(end + 1, ".") {
            end += 2;
        }
        if !self.is_symbol(end, "*") {
            return false;
        }
        let qualifier = if end > start { self.dotted() } else { Dotted::default() };
        let position =
            Position::Value { clause: Clause::Select, first, compared: None, or_query: false };
        self.note_dotted(position, &qualifier);
        self.at = end + 1;
        if self.cursor_touches() {
            self.note(Position::Star, &qualifier.names);
            self.at += 1;
        }
        self.block(block).items.push(Item::Star(qualifier.names));
        true
    }

    /// Reads the alias of an entry that began at `start`, and adds the entry.
    /// `column` is set if it is nothing but a column.
    #[inline(never)]
    fn finish_item(&mut self, block: BlockId, start: usize, column: Option<Vec<Name<'a>>>) {
        let end = self.at;
        let named = self.accept_word(&["AS"]);
        if named && self.is_cursor(self.at) {
            self.note(Position::NewName, &[]);
        }
        let is_alias = matches!(
            self.kind(self.at),
            Some(TokenKind::Word | TokenKind::QuotedName | TokenKind::Text)
        ) || (named && self.is_cursor(self.at));
        let alias = (is_alias && (named || end > start)).then_some(self.at);
        self.at += usize::from(alias.is_some());
        self.accept_cursor(Position::AfterItem(Clause::Select));
        if end == start {
            return;
        }
        let name = match (alias, &column) {
            (Some(at), _) => unquote(self.piece(at)),
            (None, Some(names)) => names.last().map(|n| n.text.clone()).unwrap_or_default(),
            (None, None) => {
                let span = self.tokens[start].span.start..self.tokens[end - 1].span.end;
                unquote_text(self.text[span].trim_end())
            }
        };
        if !name.is_empty() {
            let item = Item::Value { name, aliased: alias.is_some(), column };
            self.block(block).items.push(item);
        }
    }

    /// Reads clauses in any order. In a union, `ORDER BY` and what follows
    /// belong to the whole of it.
    pub(super) fn clauses(&mut self, block: BlockId, in_union: bool) {
        let mut last = Clause::Select;
        while self.at < self.tokens.len() {
            let at = self.at;
            if self.accept_cursor(Position::AfterItem(last)) {
                continue;
            }
            if self.is_close(at) || self.is_symbol(at, ";") {
                return;
            }
            if in_union && self.is_word(at, &["ORDER", "LIMIT", "INTO", "FOR", "LOCK"]) {
                return;
            }
            if self.is_word(at, &["WITH"]) && self.is_cursor(at + 1) {
                self.at += 1;
                self.accept_cursor(Position::Unknown); // ROLLUP
                continue;
            }
            if self.is_word(at, SET_OPERATORS)
                || self.is_word(at, &["SELECT", "WITH"])
                || self.on_duplicate()
            {
                return;
            }
            if self.accept_word(&["FROM"]) {
                last = Clause::From;
                self.tables(block, TableUse::From, false);
            } else if self.accept_word(&["WHERE"]) {
                last = Clause::Where;
                self.expression(&Place::new(last));
            } else if self.accept_word(&["HAVING"]) {
                last = Clause::Having;
                self.expression(&Place::new(last));
            } else if self.accept_word(&["GROUP", "ORDER"]) {
                last = if self.is_word(at, &["GROUP"]) { Clause::GroupBy } else { Clause::OrderBy };
                if !self.accept_cursor(Position::By) {
                    self.accept_word(&["BY"]);
                    self.expressions(last);
                }
            } else if self.accept_word(&["LIMIT"]) {
                last = Clause::Limit;
                self.expressions(last);
            } else if self.accept_word(&["WINDOW"]) {
                last = Clause::Window;
                self.windows();
            } else if self.accept_word(&["INTO", "FOR", "LOCK"]) {
                last = Clause::Other;
                const NEXT: &[&str] =
                    &["FROM", "WHERE", "GROUP", "HAVING", "ORDER", "LIMIT", "FOR", "LOCK", "INTO"];
                while !self.is_word(self.at, NEXT)
                    && !self.is_word(self.at, &["SELECT", "ON"])
                    && !self.is_word(self.at, SET_OPERATORS)
                    && !self.is_symbol(self.at, ")")
                    && !self.is_symbol(self.at, ";")
                    && self.at < self.tokens.len()
                {
                    if !self.accept_cursor(Position::Unknown) {
                        self.at += 1;
                    }
                }
            } else if self.is_word(at, JOIN_WORDS) || self.is_word(at, &["ON", "USING"]) {
                // A join after WHERE. Its table still counts.
                self.joins(block);
                if self.at == at {
                    self.gap();
                }
            } else {
                self.gap();
            }
        }
    }

    /// `ON DUPLICATE KEY UPDATE`, which belongs to an `INSERT`.
    pub(super) fn on_duplicate(&self) -> bool {
        self.is_word(self.at, &["ON"]) && self.is_word(self.at + 1, &["DUPLICATE"])
    }

    /// Reads `w AS (…), v AS (…)`.
    fn windows(&mut self) {
        loop {
            if !self.accept_cursor(Position::NewName) && self.is_name(self.at) {
                self.at += 1;
            }
            self.accept_word(&["AS"]);
            if self.is_symbol(self.at, "(") {
                self.window(Clause::Window);
            }
            if !self.accept_symbol(",") {
                return;
            }
        }
    }

    /// Reads tables and the joins between them.
    pub(super) fn tables(&mut self, block: BlockId, usage: TableUse, or_query: bool) {
        if or_query && self.is_cursor(self.at) && !self.is_symbol(self.at + 1, ".") {
            self.note(Position::Table { usage, or_query }, &[]);
        }
        let start = self.block(block).sources.len();
        self.factor(block, usage);
        self.joins_from(block, start);
    }

    fn joins(&mut self, block: BlockId) {
        self.joins_from(block, 0);
    }

    /// Reads what follows the first table. `group` is the first source that the
    /// joins here can refer to: a comma binds less than `JOIN`.
    fn joins_from(&mut self, block: BlockId, mut group: usize) {
        // Where the right side starts, for each join without a condition yet.
        let mut open_joins = Vec::new();
        loop {
            let count = self.block(block).sources.len();
            if self.is_cursor(self.at) {
                let aliased = self.block(block).sources.last().is_some_and(|s| s.alias.is_some());
                let awaits_condition = !open_joins.is_empty();
                self.accept_cursor(Position::AfterTable { aliased, awaits_condition });
            } else if self.accept_symbol(",") {
                group = count;
                open_joins.clear();
                self.factor(block, TableUse::From);
            } else if self.is_word(self.at, JOIN_WORDS) {
                let natural = self.is_word(self.at, &["NATURAL"]);
                let mut complete = false;
                while !complete && self.is_word(self.at, JOIN_WORDS) {
                    complete = self.is_word(self.at, &["JOIN", "STRAIGHT_JOIN"]);
                    self.at += 1;
                }
                if !complete {
                    self.accept_cursor(Position::JoinWord);
                    continue;
                }
                self.factor(block, TableUse::Join);
                if natural {
                    self.merge(block, group, count, None);
                } else {
                    open_joins.push(count);
                }
            } else if self.is_word(self.at, &["ON"]) && !self.on_duplicate() {
                self.at += 1;
                let right = open_joins.pop().unwrap_or(count.saturating_sub(1));
                self.seeing(block, Sources { from: group, to: count }, |p| {
                    p.expression(&Place::new(Clause::On { right }));
                });
            } else if self.is_word(self.at, &["USING"]) && !open_joins.is_empty() {
                self.at += 1;
                self.accept_cursor(Position::Unknown);
                let right = open_joins.pop().unwrap_or(count);
                let merge = self.block(block).merges.len();
                let sees = Sources { from: group, to: count };
                let columns =
                    self.seeing(block, sees, |p| p.name_list(&Position::UsingColumn(merge)));
                self.merge(block, group, right, Some(columns));
            } else {
                return;
            }
        }
    }

    fn merge(
        &mut self,
        block: BlockId,
        group: usize,
        right: usize,
        columns: Option<Vec<Name<'a>>>,
    ) {
        let to = self.block(block).sources.len();
        let merge = Merge {
            left: Sources { from: group, to: right },
            right: Sources { from: right, to },
            columns,
        };
        self.block(block).merges.push(merge);
    }

    /// Reads one table, derived table or group of joins in parentheses.
    fn factor(&mut self, block: BlockId, usage: TableUse) {
        let lateral = self.accept_word(&["LATERAL"]);
        let earlier = Sources { from: 0, to: self.block(block).sources.len() };
        let origin = if self.is_symbol(self.at, "(") {
            let open = self.at;
            if !lateral && !self.starts_query(self.at + 1) {
                self.at += 1;
                self.tables(block, TableUse::From, true);
                if !self.accept_symbol(")") && !self.is_end(self.at) {
                    self.leave_query(open);
                }
                return;
            }
            // Without LATERAL it can refer to surrounding queries only.
            let outer =
                if lateral { Some(View { block, sees: earlier }) } else { self.block(block).outer };
            self.at += 1;
            let query = self.query(outer);
            self.leave_query(open);
            Origin::Derived(query)
        } else if self.is_symbol(self.at + 1, "(")
            && !self.is_cursor(self.at)
            && (self.kind(self.at) == Some(TokenKind::Word)
                || self.is_word(self.at, &["JSON_TABLE"]))
        {
            let function = self.piece(self.at).to_uppercase();
            self.at += 1;
            self.seeing(block, earlier, |p| {
                p.parenthesized(&Place::new(Clause::From), Some(function), None);
            });
            Origin::Function
        } else if lateral && self.accept_cursor(Position::Unknown) {
            return; // a parenthesis
        } else if self.is_name(self.at) {
            let dotted = self.dotted();
            self.note_dotted(Position::Table { usage, or_query: false }, &dotted);
            if dotted.cursor.is_some() {
                // Still being typed, so it stands for no table yet.
                self.alias();
                return;
            }
            Origin::Table(dotted.names)
        } else {
            self.accept_word(&["DUAL"]);
            return;
        };

        if self.accept_word(&["PARTITION"]) && !self.accept_cursor(Position::Unknown) {
            self.skip_parentheses();
        }
        let alias = self.alias();
        let columns = if matches!(origin, Origin::Derived(_)) {
            self.name_list(&Position::NewName)
        } else {
            Vec::new()
        };
        while self.accept_word(&["USE", "FORCE", "IGNORE"]) {
            self.skip_words(&["INDEX", "KEY", "FOR", "JOIN", "ORDER", "GROUP", "BY"]);
            self.accept_cursor(Position::Unknown);
            self.skip_parentheses();
        }
        let ctes = self.env.ctes.filter(|_| usage != TableUse::Target);
        self.add_source(block, Source { origin, alias, columns, ctes });
    }

    /// Reads `AS x` or `x` if it is next.
    pub(super) fn alias(&mut self) -> Option<Name<'a>> {
        let named = self.accept_word(&["AS"]);
        if self.is_cursor(self.at) {
            if named {
                self.accept_cursor(Position::NewName);
            }
            return None;
        }
        if !self.is_name(self.at) {
            return None;
        }
        self.at += 1;
        Some(self.name(self.at - 1))
    }
}

/// The server names a column after the text it came from, or its value.
fn unquote_text(piece: &str) -> std::borrow::Cow<'_, str> {
    if piece.starts_with('`') { piece.into() } else { unquote(piece) }
}
