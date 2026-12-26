//! Parses unfinished statements.
//!
//! Nothing is ever rejected. A token that fits nowhere is counted as a gap, and
//! parsing goes on at the next clause. The token at the cursor counts as a name
//! wherever one could stand, and the parser notes what fits there.
//!
//! Only parentheses make it recurse, and their depth is limited (CMP-3).

mod expression;
mod input;
mod query;
mod statement;
mod tree;

#[cfg(test)]
pub(super) use input::MAX_DEPTH;
pub(super) use input::{Input, Typed, at_cursor, unquote, whole};
pub(super) use tree::*;

use super::Grammar;
use crate::{Span, Token, TokenKind};

struct Parser<'a> {
    text: &'a str,
    grammar: Grammar,
    tokens: &'a [Token],
    /// For each opening parenthesis, the one that closes it. One that closes
    /// nothing refers to itself.
    close: Vec<Option<usize>>,
    cursor: Option<usize>,
    asked: Option<usize>,
    at: usize,
    env: Env,
    tree: Tree<'a>,
}

/// Parses the tokens of one statement. Also accepts several without a delimiter
/// between them, as in a stored program or while one is being typed.
pub(super) fn parse<'a>(text: &'a str, input: &'a Input) -> Tree<'a> {
    let too_large =
        || Cursor { position: Position::TooLarge, qualifier: Vec::new(), env: Env::default() };
    let close = if input.too_large { None } else { input::match_parentheses(text, &input.tokens) };
    let Some(close) = close else {
        return Tree { cursor: input.cursor.map(|_| too_large()), ..Tree::default() };
    };
    let mut parser = Parser {
        text,
        grammar: input.grammar,
        tokens: &input.tokens,
        close,
        cursor: input.cursor,
        asked: input.asked,
        at: 0,
        env: Env::default(),
        tree: Tree::default(),
    };
    parser.statements();
    parser.tree
}

/// Words that start a clause or a join, and so end an expression.
const STOPS: &[&str] = &[
    "AS",
    "CROSS",
    "DELETE",
    "EXCEPT",
    "FETCH",
    "FOR",
    "FORCE",
    "FROM",
    "FULL",
    "GROUP",
    "HAVING",
    "IGNORE",
    "INNER",
    "INSERT",
    "INTERSECT",
    "INTO",
    "JOIN",
    "LEFT",
    "LIMIT",
    "LOCK",
    "NATURAL",
    "OFFSET",
    "ON",
    "ORDER",
    "PROCEDURE",
    "REPLACE",
    "RETURNING",
    "RIGHT",
    "SELECT",
    "SET",
    "STRAIGHT_JOIN",
    "UNION",
    "UPDATE",
    "USE",
    "USING",
    "VALUES",
    "WHERE",
    "WINDOW",
    "WITH",
];

/// Whether a word starts a clause or a join.
pub(super) fn is_clause_word(word: &str) -> bool {
    STOPS.iter().any(|stop| stop.eq_ignore_ascii_case(word))
}

/// Clauses that belong to all of a union.
const TAIL: &[&str] = &["ORDER", "LIMIT", "INTO", "FOR", "LOCK"];
/// More of them, which PostgreSQL has reserved.
const POSTGRES_TAIL: &[&str] = &["OFFSET", "FETCH"];

const SET_OPERATORS: &[&str] = &["UNION", "INTERSECT", "EXCEPT"];

impl<'a> Parser<'a> {
    fn is_postgres(&self) -> bool {
        self.grammar == Grammar::Postgres
    }

    fn is_tail(&self, at: usize) -> bool {
        self.is_word(at, TAIL) || (self.is_postgres() && self.is_word(at, POSTGRES_TAIL))
    }

    // Looking at tokens. None of these see a keyword at the cursor.

    fn piece(&self, at: usize) -> &'a str {
        self.tokens.get(at).map_or("", |t| &self.text[t.span.range()])
    }

    fn kind(&self, at: usize) -> Option<TokenKind> {
        self.tokens.get(at).map(|t| t.kind)
    }

    fn is_cursor(&self, at: usize) -> bool {
        self.cursor == Some(at)
    }

    /// Whether a token is one of these keywords, given in upper case.
    fn is_word(&self, at: usize, words: &[&str]) -> bool {
        !self.is_cursor(at)
            && matches!(self.kind(at), Some(TokenKind::ReservedWord | TokenKind::Word))
            && words.iter().any(|word| self.piece(at).eq_ignore_ascii_case(word))
    }

    fn is_symbol(&self, at: usize, symbol: &str) -> bool {
        matches!(self.kind(at), Some(TokenKind::Punctuation | TokenKind::Operator))
            && self.piece(at) == symbol
    }

    /// Whether a name could be here: one, or the cursor.
    fn is_name(&self, at: usize) -> bool {
        self.is_cursor(at) || matches!(self.kind(at), Some(TokenKind::Word | TokenKind::QuotedName))
    }

    /// Whether a clause starts here.
    fn is_stop(&self, at: usize) -> bool {
        self.kind(at) == Some(TokenKind::ReservedWord)
            && self.is_word(at, STOPS)
            // MySQL has words of these names too.
            && (self.is_postgres() || !self.is_word(at, &["FETCH", "OFFSET", "RETURNING"]))
            // These are also functions.
            && !(self.is_symbol(at + 1, "(")
                && self.is_word(at, &["INSERT", "LEFT", "REPLACE", "RIGHT", "VALUES"]))
    }

    /// Whether nothing of the current list or clause can follow.
    fn is_end(&self, at: usize) -> bool {
        at >= self.tokens.len()
            || self.is_close(at)
            || self.is_symbol(at, ";")
            || self.is_symbol(at, "]")
            || self.is_stop(at)
    }

    /// Whether parentheses close here. One too many is not worth stopping for.
    fn is_close(&self, at: usize) -> bool {
        self.is_symbol(at, ")") && self.close[at] != Some(at)
    }

    /// Whether a query starts here, right after an opening parenthesis.
    fn starts_query(&self, at: usize) -> bool {
        let mut at = at;
        // `((SELECT 1) UNION …` is a query and `((SELECT 1) + 2)` is not.
        while self.is_symbol(at, "(") {
            if let Some(close) = self.close[at] {
                let next = close + 1;
                let goes_on = self.is_symbol(next, ")")
                    || self.is_word(next, SET_OPERATORS)
                    || self.is_word(next, &["ORDER", "LIMIT"])
                    || (self.is_postgres() && self.is_word(next, POSTGRES_TAIL));
                if !goes_on {
                    return false;
                }
            }
            at += 1;
        }
        let at = if self.is_cursor(at) { at + 1 } else { at };
        self.is_word(at, &["SELECT", "WITH", "TABLE"])
            || (self.is_word(at, &["VALUES"])
                && (self.is_word(at + 1, &["ROW"])
                    || (self.is_postgres()
                        && (self.is_symbol(at + 1, "(") || self.is_cursor(at + 1)))))
    }

    // Moving on.

    fn accept_word(&mut self, words: &[&str]) -> bool {
        let found = self.is_word(self.at, words);
        self.at += usize::from(found);
        found
    }

    fn accept_symbol(&mut self, symbol: &str) -> bool {
        let found = self.is_symbol(self.at, symbol);
        self.at += usize::from(found);
        found
    }

    fn skip_words(&mut self, words: &[&str]) {
        while self.accept_word(words) {}
    }

    /// Skips a token that fits nowhere.
    fn gap(&mut self) {
        self.tree.gaps += 1;
        self.at += 1;
    }

    /// Skips the rest of a pair of parentheses, starting anywhere inside.
    fn skip_to_close(&mut self) {
        while self.at < self.tokens.len()
            && !self.is_symbol(self.at, ";")
            && !self.is_word(self.at, &["FROM", "WHERE", "SELECT"])
        {
            if self.accept_symbol(")") {
                return;
            }
            self.at = match self.close[self.at] {
                Some(close) => close + 1,
                None => self.at + 1,
            };
        }
    }

    /// Skips `(…)` if it is next.
    fn skip_parentheses(&mut self) {
        if self.accept_symbol("(") {
            self.skip_to_close();
        }
    }

    /// Leaves the parentheses of a query that opened at `open`.
    fn leave_query(&mut self, open: usize) {
        if !self.accept_symbol(")")
            && let Some(close) = self.close[open]
            && close >= self.at
        {
            self.tree.gaps += 1;
            self.at = close + 1;
        }
    }

    // Names.

    fn name(&self, at: usize) -> Name<'a> {
        let span = self.tokens[at].span;
        let text = if self.kind(at) == Some(TokenKind::QuotedName) {
            input::unquote(self.piece(at))
        } else {
            self.grammar.fold(self.piece(at))
        };
        Name { text, span }
    }

    /// Reads `a`, `a.b` or `a.b.c`. Expects to be on a name. The last part is
    /// missing in `a.` with something else behind it.
    fn dotted(&mut self) -> Dotted<'a> {
        let mut found = Dotted { names: vec![self.name(self.at)], cursor: None };
        loop {
            if self.is_cursor(self.at) {
                found.cursor = Some(found.names.len() - 1);
            }
            self.at += 1;
            if !self.is_symbol(self.at, ".") || !self.is_name(self.at + 1) {
                break;
            }
            self.at += 1;
            found.names.push(self.name(self.at));
        }
        found
    }

    /// Reads `(a, b)` if it is next, and returns the names without the one at the
    /// cursor. Notes `position` there.
    fn name_list(&mut self, position: &Position<'a>) -> Vec<Name<'a>> {
        let mut names = Vec::new();
        if !self.accept_symbol("(") {
            return names;
        }
        loop {
            if self.is_name(self.at) {
                let mut dotted = self.dotted();
                self.ask(position, &dotted);
                if dotted.cursor.is_some() {
                    self.note_dotted(position.clone(), &dotted);
                } else if let Some(name) = dotted.names.pop() {
                    names.push(name);
                }
            } else if self.accept_symbol(")") || self.is_end(self.at) {
                return names;
            } else if !self.accept_symbol(",") {
                self.gap();
            }
        }
    }

    /// Reads `(a, b)` or `(a int, b text)`, names that a source gives its columns.
    fn new_columns(&mut self) -> Vec<Name<'a>> {
        if !self.is_postgres() {
            return self.name_list(&Position::NewName);
        }
        let mut names = Vec::new();
        if !self.is_symbol(self.at, "(") {
            return names;
        }
        let end = self.close[self.at].unwrap_or(self.tokens.len());
        self.at += 1;
        while self.at < end {
            if self.accept_cursor(Position::NewName) {
                // Still being typed.
            } else if self.is_name(self.at) {
                names.push(self.name(self.at));
            }
            // A type, which can hold a comma: `numeric(10, 2)`.
            while self.at < end && !self.is_symbol(self.at, ",") {
                let next = self.close[self.at].filter(|&close| close > self.at);
                self.at = next.unwrap_or(self.at) + 1;
            }
            self.at += 1;
        }
        self.at = (end + 1).min(self.tokens.len());
        names
    }

    /// Reads a type after `::`.
    fn type_name(&mut self) {
        if self.accept_cursor(Position::Type) {
            return;
        }
        if self.is_name(self.at) {
            let dotted = self.dotted();
            self.note_dotted(Position::Type, &dotted);
        } else {
            self.accept_word(&["ARRAY"]);
        }
        // `double precision`, `character varying`, `timestamp with time zone`
        self.skip_words(&["PRECISION", "VARYING"]);
        self.skip_parentheses();
        if self.is_word(self.at, &["WITH", "WITHOUT"]) && self.is_word(self.at + 1, &["TIME"]) {
            self.at += 3;
        }
        while self.is_symbol(self.at, "[") {
            self.at += 1 + usize::from(self.kind(self.at + 1) == Some(TokenKind::Number));
            self.accept_symbol("]");
        }
        self.at = self.at.min(self.tokens.len());
    }

    // The cursor.

    /// Notes what fits at the cursor, unless something did before.
    fn note(&mut self, position: Position<'a>, qualifier: &[Name<'a>]) {
        if self.tree.cursor.is_none() {
            let qualifier = qualifier.to_vec();
            self.tree.cursor = Some(Cursor { position, qualifier, env: self.env });
        }
    }

    /// Notes what the name that a definition is wanted for is used as. Call it right
    /// after reading a name.
    fn ask(&mut self, position: &Position<'a>, dotted: &Dotted<'a>) {
        let Some(start) = self.asked else { return };
        if let Some(at) = dotted.names.iter().position(|name| name.span.start == start) {
            let (names, next) = (dotted.names.clone(), self.piece(self.at));
            let position = position.clone();
            self.tree.asked = Some(Asked { position, names, at, next, env: self.env });
        }
    }

    fn note_dotted(&mut self, position: Position<'a>, dotted: &Dotted<'a>) {
        self.ask(&position, dotted);
        if let Some(at) = dotted.cursor {
            self.note(position, &dotted.names[..at]);
        }
    }

    /// If the cursor is next, notes what fits and moves past it.
    fn accept_cursor(&mut self, position: Position<'a>) -> bool {
        let found = self.is_cursor(self.at);
        if found {
            self.note(position, &[]);
            self.at += 1;
        }
        found
    }

    /// Whether the cursor touches the end of the token before it.
    fn cursor_touches(&self) -> bool {
        self.is_cursor(self.at)
            && self.at > 0
            && self.tokens[self.at].span == {
                let end = self.tokens[self.at - 1].span.end;
                Span::new(end, end)
            }
    }

    // Blocks.

    fn new_block(&mut self, kind: BlockKind, outer: Option<View>) -> BlockId {
        self.tree.blocks.push(Block {
            kind,
            outer,
            items: Vec::new(),
            sources: Vec::new(),
            merges: Vec::new(),
            listed: Vec::new(),
        });
        self.tree.blocks.len() - 1
    }

    fn block(&mut self, id: BlockId) -> &mut Block<'a> {
        &mut self.tree.blocks[id]
    }

    fn add_source(&mut self, block: BlockId, source: Source<'a>) {
        let sources = &mut self.block(block).sources;
        sources.push(source);
        let at = sources.len() - 1;
        self.tree.steps.push(Step::Source(block, at));
    }

    /// Runs `work` where only these sources of `block` can be used.
    fn seeing<T>(&mut self, block: BlockId, sees: Sources, work: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.env.view.replace(View { block, sees });
        let result = work(self);
        self.env.view = saved;
        result
    }
}

/// Names with dots between them.
#[derive(Default)]
struct Dotted<'a> {
    names: Vec<Name<'a>>,
    /// Which of them is at the cursor.
    cursor: Option<usize>,
}
