//! Queries: CTEs, unions, select lists, joins and clauses.

use super::{
    BlockId, BlockKind, Clause, Cte, Dotted, Item, Merge, Name, Origin, POSTGRES_TAIL, Parser,
    Position, Query, QueryId, SET_OPERATORS, Source, Sources, Step, TableUse, Term, TokenKind,
    View, expression::Place, input::unquote,
};
use crate::Span;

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
            if self.is_postgres() {
                self.skip_words(&["NOT", "MATERIALIZED"]);
            }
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
            if self.is_postgres() && self.is_word(self.at, &["SEARCH", "CYCLE"]) {
                self.tree.gaps += 1; // it adds columns
                while !self.is_end(self.at)
                    && !self.is_symbol(self.at, ",")
                    && !self.is_change(self.at)
                {
                    self.at += 1;
                }
            }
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
        if self.is_postgres() && self.is_change(self.at) {
            let query = self.tree.queries.len();
            self.tree.queries.push(Query::default());
            if let Some(block) = self.change() {
                self.tree.queries[query].first = Some(Term::Block(block));
                self.tree.steps.push(Step::Output(block));
            }
        } else {
            self.query_body(outer);
        }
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
        if (in_union || !bare) && self.is_tail(self.at) {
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
                if p.is_postgres() {
                    p.skip_words(&["ALL", "DISTINCT"]);
                    if p.is_word(p.at, &["ON"]) && p.is_symbol(p.at + 1, "(") {
                        p.at += 1;
                        p.parenthesized(&Place::new(Clause::OrderBy), Some(String::new()), None);
                    }
                } else {
                    p.skip_words(SELECT_OPTIONS);
                }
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
        let postgres = self.is_postgres();
        loop {
            self.accept_cursor(Position::Unknown); // ROW
            if !(self.accept_word(&["ROW"]) || (postgres && self.is_symbol(self.at, "("))) {
                break;
            }
            self.accept_symbol("(");
            let mut count = 0;
            loop {
                let start = self.at;
                self.expression(&Place { first: count == 0, ..Place::new(Clause::Values) });
                if first {
                    let name = if postgres {
                        format!("column{}", count + 1)
                    } else {
                        format!("column_{count}")
                    }
                    .into();
                    let span = self.span_from(start);
                    let item = Item::Value { name, aliased: false, span, column: None };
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

    /// The text from a token to the last one that was read.
    fn span_from(&self, start: usize) -> Span {
        let place = |at: usize| self.tokens.get(at).map(|t| t.span).unwrap_or_default();
        let last = place(self.at.saturating_sub(1).max(start));
        Span::new(place(start).start, last.end)
    }

    /// Reads `RETURNING …` if it is next.
    pub(super) fn returning(&mut self, block: BlockId) {
        if !self.is_postgres() || !self.accept_word(&["RETURNING"]) {
            return;
        }
        let mut first = true;
        loop {
            self.item(block, first);
            first = false;
            while !self.is_end(self.at) && !self.is_symbol(self.at, ",") {
                self.gap();
            }
            if !self.accept_symbol(",") {
                return;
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
        ) || (named && self.is_cursor(self.at))
            || (named && self.is_postgres() && self.kind(self.at) == Some(TokenKind::ReservedWord));
        let alias = (is_alias && (named || end > start)).then_some(self.at);
        self.at += usize::from(alias.is_some());
        self.accept_cursor(Position::AfterItem(Clause::Select));
        if end == start {
            return;
        }
        let name = match (alias, &column) {
            (Some(at), _) if self.is_postgres() => self.name(at).text,
            (Some(at), _) => unquote(self.piece(at)),
            (None, Some(names)) => names.last().map(|n| n.text.clone()).unwrap_or_default(),
            (None, None) if self.is_postgres() => self.postgres_column(start, end),
            (None, None) => {
                let span = self.tokens[start].span.start..self.tokens[end - 1].span.end;
                unquote_text(self.text[span].trim_end())
            }
        };
        if !name.is_empty() {
            let span = match (alias, column.as_ref().and_then(|names| names.last())) {
                (Some(at), _) => self.tokens[at].span,
                (None, Some(column)) => column.span,
                (None, None) => {
                    Span::new(self.tokens[start].span.start, self.tokens[end - 1].span.end)
                }
            };
            let item = Item::Value { name, aliased: alias.is_some(), span, column };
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
            if in_union && self.is_tail(at) {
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
                || (self.is_postgres() && self.is_word(at, &["RETURNING"]))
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
            } else if self.is_postgres() && self.accept_word(&["OFFSET"]) {
                last = Clause::Limit;
                self.expressions(last);
                self.skip_words(&["ROW", "ROWS"]);
            } else if self.is_postgres() && self.accept_word(&["FETCH"]) {
                last = Clause::Limit;
                self.skip_words(&["FIRST", "NEXT"]);
                if !self.is_word(self.at, &["ROW", "ROWS"]) {
                    self.at += 1; // how many
                }
                self.skip_words(&["ROW", "ROWS", "ONLY", "WITH", "TIES"]);
                self.at = self.at.min(self.tokens.len());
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
                    && !(self.is_postgres() && self.is_word(self.at, POSTGRES_TAIL))
                    && !self.is_symbol(self.at, ")")
                    && !self.is_symbol(self.at, ";")
                    && self.at < self.tokens.len()
                {
                    if !self.accept_cursor(Position::Unknown) {
                        self.at += 1;
                    }
                }
            } else if self.is_join(at) || self.is_word(at, &["ON", "USING"]) {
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

    /// `ON DUPLICATE KEY UPDATE` or `ON CONFLICT`, which belong to an `INSERT`.
    pub(super) fn on_duplicate(&self) -> bool {
        let word = if self.is_postgres() { "CONFLICT" } else { "DUPLICATE" };
        self.is_word(self.at, &["ON"]) && self.is_word(self.at + 1, &[word])
    }

    /// Whether a word that belongs to a join is next.
    fn is_join(&self, at: usize) -> bool {
        self.is_word(at, JOIN_WORDS) || (self.is_postgres() && self.is_word(at, &["FULL"]))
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
            } else if self.is_join(self.at) {
                let natural = self.is_word(self.at, &["NATURAL"]);
                let mut complete = false;
                while !complete && self.is_join(self.at) {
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
    pub(super) fn factor(&mut self, block: BlockId, usage: TableUse) {
        let lateral = self.accept_word(&["LATERAL"]);
        if self.is_postgres() {
            self.accept_word(&["ONLY"]);
        }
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
        } else if self.is_postgres() && self.is_function() {
            self.table_function(block, earlier);
            Origin::Function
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

        if self.is_postgres() {
            return self.postgres_source(block, origin, usage);
        }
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

    /// Whether a function with or without its schema is next.
    fn is_function(&self) -> bool {
        let mut at = self.at;
        while self.is_name(at) && self.is_symbol(at + 1, ".") && at < self.at + 4 {
            at += 2;
        }
        let rows = self.is_word(at, &["ROWS"]) && self.is_word(at + 1, &["FROM"]);
        rows || (!self.is_cursor(at) && self.is_name(at) && self.is_symbol(at + 1, "("))
    }

    fn table_function(&mut self, block: BlockId, earlier: Sources) {
        if self.accept_word(&["ROWS"]) {
            self.at += 1;
            return self.skip_parentheses();
        }
        let mut dotted = self.dotted();
        let (clause, first) = (Clause::From, false);
        self.ask(&Position::Value { clause, first, compared: None, or_query: false }, &dotted);
        let name = dotted.names.pop().map(|n| n.text.to_uppercase());
        self.seeing(block, earlier, |p| {
            p.parenthesized(&Place::new(Clause::From), name, None);
        });
    }

    /// Reads what follows a table or function in PostgreSQL, and adds it.
    fn postgres_source(&mut self, block: BlockId, origin: Origin<'a>, usage: TableUse) {
        self.accept_symbol("*");
        if self.accept_word(&["TABLESAMPLE"]) {
            self.gap(); // the method
            self.skip_parentheses();
        }
        if self.is_word(self.at, &["WITH"]) && self.is_word(self.at + 1, &["ORDINALITY"]) {
            self.at += 2;
        }
        let bare_columns = self.is_word(self.at, &["AS"]) && self.is_symbol(self.at + 1, "(");
        self.at += usize::from(bare_columns);
        let alias = if bare_columns { None } else { self.alias() };
        // After INSERT INTO they are the columns to fill.
        let columns = if alias.is_some() || bare_columns { self.new_columns() } else { Vec::new() };
        let ctes = self.env.ctes.filter(|_| usage != TableUse::Target);
        self.add_source(block, Source { origin, alias, columns, ctes });
    }

    /// What PostgreSQL calls a column without an alias, from the text it came from.
    fn postgres_column(&self, start: usize, end: usize) -> std::borrow::Cow<'a, str> {
        let mut at = start;
        while self.is_name(at) && self.is_symbol(at + 1, ".") && at + 2 < end {
            at += 2;
        }
        if self.is_word(start, &["CASE"]) {
            return "case".into();
        }
        let calls = self.is_symbol(at + 1, "(")
            && matches!(self.kind(at), Some(TokenKind::Word | TokenKind::ReservedWord));
        // Up to the end of it, a cast, or OVER and the like.
        let whole = |next: usize| {
            next >= end || self.is_symbol(next, "::") || self.is_word(next, &["FILTER", "OVER"])
        };
        let known = if calls {
            self.close[at + 1].is_some_and(|close| whole(close + 1))
        } else {
            self.is_name(at) && whole(at + 1)
        };
        if known { self.name(at).text } else { "?column?".into() }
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
