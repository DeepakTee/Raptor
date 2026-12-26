//! Expressions: where a value or an operator fits, and the columns they name.

use super::{Clause, ColumnName, Name, Parser, Position, TokenKind};

/// Where an expression stands.
#[derive(Clone, Debug)]
pub(super) struct Place<'a> {
    pub clause: Clause,
    /// An entry of a select list, which a name can follow as an alias.
    pub item: bool,
    /// Inside parentheses, where `ORDER BY` can be part of a function call.
    pub inside: bool,
    /// The function whose argument this is, in upper case.
    pub function: Option<String>,
    /// The column this is compared with or assigned to.
    pub compared: Option<Vec<Name<'a>>>,
    /// The start is the start of the clause.
    pub first: bool,
    /// A query can stand here too.
    pub or_query: bool,
}

impl<'a> Place<'a> {
    pub fn new(clause: Clause) -> Self {
        Self {
            clause,
            item: false,
            inside: false,
            function: None,
            compared: None,
            first: true,
            or_query: false,
        }
    }
}

/// Reserved words that stand for a value.
const CONSTANTS: &[&str] = &[
    "CURRENT_CATALOG",
    "CURRENT_DATE",
    "CURRENT_ROLE",
    "CURRENT_SCHEMA",
    "CURRENT_TIME",
    "CURRENT_TIMESTAMP",
    "CURRENT_USER",
    "DEFAULT",
    "FALSE",
    "LOCALTIME",
    "LOCALTIMESTAMP",
    "MAXVALUE",
    "NULL",
    "SESSION_USER",
    "SYSTEM_USER",
    "TRUE",
    "USER",
    "UTC_DATE",
    "UTC_TIME",
    "UTC_TIMESTAMP",
];

/// Reserved words that a parenthesis can follow without a function call.
const OPERATORS: &[&str] = &[
    "ALL",
    "AND",
    "BETWEEN",
    "BINARY",
    "BY",
    "CASE",
    "DISTINCT",
    "DISTINCTROW",
    "DIV",
    "ELSE",
    "END",
    "EXISTS",
    "ILIKE",
    "IN",
    "INTERVAL",
    "IS",
    "LIKE",
    "NOT",
    "OF",
    "OR",
    "OVER",
    "OVERLAPS",
    "REGEXP",
    "RLIKE",
    "SIMILAR",
    "THEN",
    "WHEN",
    "XOR",
];

/// Functions whose first argument is a word such as `DAY`, and `OVER (`, where
/// it is a window's name.
const WORD_FIRST: &[&str] = &["EXTRACT", "GET_FORMAT", "OVER", "TIMESTAMPADD", "TIMESTAMPDIFF"];
/// Functions with `FROM` between their arguments.
const WITH_FROM: &[&str] = &["EXTRACT", "MID", "OVERLAY", "SUBSTR", "SUBSTRING", "TRIM"];

/// How far an expression has been read.
struct Progress<'a> {
    start: usize,
    expects_value: bool,
    compared: Option<Vec<Name<'a>>>,
    /// Nothing has come before in this condition.
    condition_starts: bool,
    /// The last value, if it is a column and all of its condition so far.
    lone: Option<Vec<Name<'a>>>,
    /// The expression so far, if it is a single column.
    only: Option<Vec<Name<'a>>>,
    /// Values and operators so far.
    parts: usize,
    /// After `INTERVAL`, until its unit.
    interval: bool,
    /// After `ASC`, `DESC` or `WITH ROLLUP`.
    ordered: bool,
}

impl<'a> Progress<'a> {
    fn operator(&mut self) {
        self.expects_value = true;
        self.parts += 1;
    }

    fn value(&mut self, column: Option<Vec<Name<'a>>>) {
        self.expects_value = false;
        self.parts += 1;
        self.only.clone_from(&column);
        self.lone = column.filter(|_| self.condition_starts);
        self.condition_starts = false;
        self.compared = None;
    }
}

/// What a token means for the expression around it.
enum Part<'a> {
    /// The expression ended before it.
    End,
    /// Neither a value nor an operator.
    Nothing,
    Operator,
    Value(Option<Vec<Name<'a>>>),
    /// A value that goes on with the parentheses that are next.
    Parentheses {
        function: Option<String>,
        compared: Option<Vec<Name<'a>>>,
    },
    /// The same, for `EXISTS` and the like.
    Subquery,
}

/// Parentheses after a function's name. It is in upper case, or empty if it
/// cannot be a built-in one.
fn call<'a>(function: impl Into<String>) -> Part<'a> {
    Part::Parentheses { function: Some(function.into()), compared: None }
}

impl<'a> Parser<'a> {
    /// Reads expressions with commas between them.
    pub(super) fn expressions(&mut self, clause: Clause) {
        let mut place = Place::new(clause);
        loop {
            self.expression(&place);
            if !self.accept_symbol(",") {
                return;
            }
            place.first = false;
        }
    }

    /// Reads up to a comma, a clause or the end of the parentheses. Returns the
    /// column if there was nothing else.
    ///
    /// This is on the stack once for each parenthesis, so it leaves all it can to
    /// functions that return before the next one.
    pub(super) fn expression(&mut self, place: &Place<'a>) -> Option<Vec<Name<'a>>> {
        let mut progress = Progress {
            start: self.at,
            expects_value: true,
            compared: place.compared.clone(),
            condition_starts: true,
            lone: None,
            only: None,
            parts: 0,
            interval: false,
            ordered: false,
        };
        while self.at < self.tokens.len() {
            match self.part(place, &mut progress) {
                Part::End => break,
                Part::Nothing => {}
                Part::Operator => progress.operator(),
                Part::Value(column) => progress.value(column),
                Part::Parentheses { function, compared } => {
                    self.parenthesized(place, function, compared);
                    progress.value(None);
                }
                Part::Subquery => {
                    self.query_parentheses();
                    progress.value(None);
                }
            }
        }
        progress.only.filter(|_| progress.parts == 1)
    }

    /// Reads the next token of an expression, or a whole name.
    #[inline(never)]
    fn part(&mut self, place: &Place<'a>, progress: &mut Progress<'a>) -> Part<'a> {
        let at = self.at;
        if self.is_cursor(at) && !progress.expects_value && !self.is_symbol(at + 1, ".") {
            self.accept_cursor(if progress.ordered {
                Position::AfterItem(place.clause)
            } else if progress.interval {
                Position::Unknown // a unit such as DAY
            } else {
                Position::AfterValue(place.clause)
            });
            // It may be the start of an operator or of a value.
            return Part::Operator;
        }
        if self.is_symbol(at, ",") || (!self.is_cursor(at) && self.ends(place)) {
            return Part::End;
        }
        if self.is_name(at) {
            return self.name_part(place, progress);
        }
        match self.tokens[at].kind {
            TokenKind::Text => {
                let joined = at > 0 && self.kind(at - 1) == Some(TokenKind::Text);
                if !progress.expects_value && !joined && place.item {
                    return Part::End; // an alias
                }
            }
            TokenKind::Number | TokenKind::Placeholder | TokenKind::Variable => {}
            TokenKind::Punctuation if self.is_symbol(at, "(") => {
                return Part::Parentheses { function: None, compared: None };
            }
            TokenKind::Operator if self.is_symbol(at, "*") && progress.expects_value => {}
            TokenKind::Operator if self.is_symbol(at, "::") => {
                self.at += 1;
                self.type_name();
                return Part::Nothing; // still the same value
            }
            TokenKind::Punctuation if self.is_postgres() && self.is_symbol(at, "[") => {
                self.brackets(place);
                return Part::Value(None);
            }
            TokenKind::Punctuation
                if self.is_postgres() && self.is_symbol(at, ".") && !progress.expects_value =>
            {
                // `(row).field`, `(row).*` or a collation's name
                self.at += 1;
                self.at += usize::from(self.is_symbol(self.at, "*") || self.is_name(self.at));
                return Part::Value(None);
            }
            TokenKind::Operator => {
                let is = |symbols: &[&str]| symbols.iter().any(|s| self.is_symbol(at, s));
                const COMPARE: &[&str] = &["=", "<>", "!=", "<=>", "<", ">", "<=", ">="];
                progress.compared = progress.lone.take().filter(|_| is(COMPARE));
                progress.condition_starts = is(&["&&", "||"]);
                self.at += 1;
                return Part::Operator;
            }
            TokenKind::ReservedWord => return self.reserved_part(place, progress),
            _ => {
                self.gap();
                return Part::Nothing;
            }
        }
        self.at += 1;
        Part::Value(None)
    }

    fn name_part(&mut self, place: &Place<'a>, progress: &mut Progress<'a>) -> Part<'a> {
        let at = self.at;
        if self.is_postgres()
            && !self.is_cursor(at)
            && let Some(part) = self.postgres_word(progress)
        {
            return part;
        }
        if !progress.expects_value && !self.is_cursor(at) {
            let calls = self.is_symbol(at + 1, "(");
            if progress.interval {
                progress.interval = false;
                self.at += 1;
                return Part::Nothing;
            }
            if self.is_infix(at, place.clause) {
                self.at += 1;
                progress.lone = None;
                return Part::Operator;
            }
            if self.is_word(at, &["AGAINST"]) && calls {
                self.at += 1;
                return call("AGAINST");
            }
            if !calls && !self.is_symbol(at + 1, ".") {
                if place.item {
                    return Part::End; // an alias
                }
                self.gap();
                return Part::Operator;
            }
            self.tree.gaps += 1;
        }
        if self.introduces_text(at) {
            self.at += 1;
            return Part::Nothing;
        }
        let first = at == progress.start;
        let position = Position::Value {
            clause: place.clause,
            first: place.first && first,
            compared: progress.compared.take(),
            or_query: place.or_query && first,
        };
        let dotted = self.dotted();
        self.note_dotted(position, &dotted);
        if self.is_symbol(self.at, "(") {
            return call(match &dotted.names[..] {
                [name] => name.text.to_uppercase(),
                _ => String::new(),
            });
        }
        if self.accept_symbol(".") {
            // `t.*`, or `t.` with the column still missing.
            self.accept_symbol("*");
            return Part::Value(None);
        }
        if dotted.cursor.is_none() {
            let (names, env) = (dotted.names.clone(), self.env);
            self.tree.names.push(ColumnName { names, env, clause: place.clause });
        }
        Part::Value(Some(dotted.names))
    }

    /// Words of PostgreSQL that are names in other places.
    #[inline(never)]
    fn postgres_word(&mut self, progress: &mut Progress<'a>) -> Option<Part<'a>> {
        let at = self.at;
        let next = |words: &[&str]| self.is_word(at + 1, words);
        // `f(name => 1)`: the name of a parameter.
        if self.is_symbol(at + 1, "=>") || self.is_symbol(at + 1, ":=") {
            self.at += 2;
            return Some(Part::Operator);
        }
        if self.is_word(at, &["GROUPING"]) && next(&["SETS"]) {
            self.at += 2;
            return Some(call("GROUPING SETS"));
        }
        if progress.expects_value {
            // `timestamp with time zone '…'`
            let zone = self.is_word(at, &["TIME", "TIMESTAMP"])
                && next(&["WITH", "WITHOUT"])
                && self.is_text(at + 4);
            self.at += if zone { 4 } else { 0 };
            return zone.then_some(Part::Nothing);
        }
        if self.is_word(at, &["AT"]) && next(&["TIME"]) {
            self.at += 3;
            return Some(Part::Operator);
        }
        if self.is_word(at, &["NULLS"]) && (progress.ordered || next(&["FIRST", "LAST"])) {
            self.at += 1 + usize::from(next(&["FIRST", "LAST"]));
            progress.ordered = true;
            return Some(Part::Nothing);
        }
        if self.is_word(at, &["WITHIN"]) && next(&["GROUP"]) && self.is_symbol(at + 2, "(") {
            self.at += 2;
            return Some(call("OVER"));
        }
        if self.is_word(at, &["ESCAPE"]) {
            self.at += 1;
            return Some(Part::Operator);
        }
        None
    }

    /// Reads `[…]`: the elements of an array, an index or a slice.
    fn brackets(&mut self, outside: &Place<'a>) {
        self.at += 1;
        let place = Place { inside: true, first: false, ..Place::new(outside.clause) };
        loop {
            self.expression(&place);
            if self.accept_symbol("]") || !self.accept_symbol(",") {
                return;
            }
        }
    }

    fn reserved_part(&mut self, place: &Place<'a>, progress: &mut Progress<'a>) -> Part<'a> {
        let at = self.at;
        let calls = self.is_symbol(at + 1, "(");
        self.at += 1;
        if self.is_postgres() {
            if calls && self.is_word(at, &["ALL", "ANY", "SOME"]) {
                return Part::Parentheses { function: None, compared: None };
            }
            if calls && self.is_word(at, &["FILTER"]) {
                self.at += 1;
                self.accept_word(&["WHERE"]);
                self.expression(&Place { inside: true, ..Place::new(place.clause) });
                self.accept_symbol(")");
                return Part::Value(None);
            }
            if self.is_word(at, &["ARRAY"]) && self.is_symbol(at + 1, "[") {
                return Part::Nothing; // the brackets are next
            }
            if self.is_word(at, &["DISTINCT"]) && self.is_word(at + 1, &["FROM"]) {
                self.at += 1; // IS DISTINCT FROM
                return Part::Operator;
            }
            if self.is_word(at, &["ISNULL", "NOTNULL"]) {
                return Part::Value(None);
            }
        }
        if calls && self.is_word(at, &["IN"]) {
            return Part::Parentheses { function: None, compared: progress.lone.take() };
        }
        if calls && self.is_word(at, &["EXISTS", "ALL"]) {
            return Part::Subquery;
        }
        if calls && self.is_word(at, &["OVER"]) {
            return call("OVER");
        }
        if calls && !self.is_word(at, OPERATORS) {
            return call(self.piece(at).to_uppercase());
        }
        if self.is_word(at, &["OVER", "COLLATE"]) {
            // The name of a window or a collation.
            self.at += usize::from(self.is_name(self.at));
            return Part::Value(None);
        }
        if self.is_word(at, &["ASC", "DESC", "WITH"]) {
            // WITH ROLLUP: `ends` stops at any other.
            self.at += usize::from(self.is_word(at, &["WITH"]));
            progress.ordered = true;
            return Part::Value(None);
        }
        if self.is_word(at, &["END"]) || self.is_word(at, CONSTANTS) {
            return Part::Value(None);
        }
        if self.is_word(at, &["NOT"]) && !progress.expects_value {
            return Part::Nothing; // NOT IN, NOT LIKE
        }
        if self.is_word(at, &["ORDER", "PARTITION"]) && self.accept_cursor(Position::By) {
            return Part::Nothing;
        }
        // An operator, or a word that says what comes next.
        progress.interval |= self.is_word(at, &["INTERVAL"]);
        progress.condition_starts = self.is_word(at, &["AND", "OR", "XOR", "NOT", "WHEN"]);
        progress.lone = None;
        progress.compared = None;
        Part::Operator
    }

    /// Whether the expression ends before the current token.
    fn ends(&self, place: &Place<'_>) -> bool {
        let at = self.at;
        if self.is_word(at, &["WITH"]) && self.is_word(at + 1, &["ROLLUP"]) {
            return false;
        }
        if self.is_postgres() && place.clause == Clause::Limit && self.is_word(at, &["ROW", "ROWS"])
        {
            return true;
        }
        match place.function.as_deref() {
            Some("OVER") if self.is_word(at, &["ROWS", "RANGE", "GROUPS"]) => return true,
            // `ON CONFLICT (a) WHERE b DO …` and `WHEN MATCHED AND c THEN …`
            Some("DO") if self.is_word(at, &["DO"]) => return true,
            Some("MERGE") if self.is_word(at, &["THEN", "WHEN"]) => return true,
            Some("AGAINST") if self.is_word(at, &["IN", "WITH"]) => return true,
            Some("JSON_TABLE") if self.is_word(at, &["COLUMNS"]) => return true,
            Some("JSON_VALUE") if self.is_word(at, &["RETURNING"]) => return true,
            _ => {}
        }
        self.is_end(at) && !(place.inside && self.is_word(at, &["ORDER"]))
    }

    /// Operators that are not reserved. Alone they could be an alias.
    fn is_infix(&self, at: usize, clause: Clause) -> bool {
        (clause == Clause::Limit && self.is_word(at, &["OFFSET"]))
            || (self.is_word(at, &["MEMBER"]) && self.is_word(at + 1, &["OF"]))
            || (self.is_word(at, &["SOUNDS"]) && self.is_word(at + 1, &["LIKE"]))
            || (self.is_word(at, &["ESCAPE"]) && self.is_text(at + 1))
    }

    /// A text, or a placeholder that can become one (PAR-8).
    fn is_text(&self, at: usize) -> bool {
        matches!(self.kind(at), Some(TokenKind::Text | TokenKind::Placeholder))
    }

    /// `N'…'`, `_utf8mb4'…'`, `DATE '…'` and `{d '…'}`.
    fn introduces_text(&self, at: usize) -> bool {
        self.is_text(at + 1)
            && (self.is_postgres()
                || self.is_word(at, &["N", "DATE", "TIME", "TIMESTAMP"])
                || (self.kind(at) == Some(TokenKind::Word) && self.piece(at).starts_with('_'))
                || (at > 0 && self.is_symbol(at - 1, "{")))
    }

    /// Reads `(…)`: a query, arguments or a nested expression.
    pub(super) fn parenthesized(
        &mut self,
        outside: &Place<'a>,
        function: Option<String>,
        compared: Option<Vec<Name<'a>>>,
    ) {
        if self.starts_query(self.at + 1) {
            return self.query_parentheses();
        }
        let open = self.at;
        self.at += 1;
        if self.is_postgres() && function.as_deref() == Some("ROWS FROM") {
            return self.skip_to_close();
        }
        let is = |names: &[&str]| function.as_deref().is_some_and(|f| names.contains(&f));
        if is(WORD_FIRST) && !self.is_cursor(self.at) && self.kind(self.at) == Some(TokenKind::Word)
        {
            self.at += 1;
        }
        let mut place = Place {
            clause: outside.clause,
            item: false,
            inside: true,
            compared,
            first: false,
            or_query: function.is_none() && outside.clause != Clause::Values,
            function: function.clone(),
        };
        let mut took_from = false;
        loop {
            self.expression(&place);
            place.or_query = false;
            if self.accept_symbol(")") {
                return;
            }
            if self.accept_symbol(",") {
                if is(&["CONVERT"]) {
                    return self.skip_to_close(); // a type
                }
                continue;
            }
            // An unclosed call leaves FROM to the query, unless it always has one.
            let own = self.close[open].is_some() || is(&["EXTRACT", "OVERLAY"]);
            let more = is(WITH_FROM) && own && !took_from;
            if (more && self.accept_word(&["FROM"]))
                || (is(WITH_FROM) && self.accept_word(&["FOR"]))
            {
                took_from = true;
                continue;
            }
            // `CAST(x AS type)`, `CONVERT(x USING charset)`, `JSON_VALUE(… ON EMPTY)`.
            if self.is_word(
                self.at,
                &["AS", "COLUMNS", "GROUPS", "IN", "RANGE", "RETURNING", "ROWS", "WITH"],
            ) || (self.is_word(self.at, &["ON"]) && is(&["JSON_VALUE"]))
                || (self.is_word(self.at, &["USING"]) && is(&["CHAR", "CONVERT"]))
            {
                self.at += 1;
                self.skip_to_close();
            }
            return;
        }
    }

    /// Reads the `(…)` of a window.
    pub(super) fn window(&mut self, clause: Clause) {
        self.parenthesized(&Place::new(clause), Some("OVER".into()), None);
    }

    /// Reads `(…)` around a query in an expression.
    fn query_parentheses(&mut self) {
        let open = self.at;
        self.at += 1;
        self.query(self.env.view);
        self.leave_query(open);
    }
}
