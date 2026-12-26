//! Cuts text into tokens. They touch and cover every byte, whatever the text.
//!
//! Follows `scan.l` of the server, and `psql` in where a statement ends.

use super::{Postgres, words};
use crate::{Span, Token, TokenKind, placeholder::placeholder_length};

/// Iterates over the tokens of a text.
pub(super) struct Lexer<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    dialect: &'a Postgres,
    head: Head,
    /// Open parentheses in this statement.
    depth: usize,
    /// Open `BEGIN ATOMIC` and `CASE` in the body of a function.
    blocks: usize,
    /// The previous token that is not trivia was `BEGIN`.
    after_begin: bool,
    /// What is open around this place, for the `:` of a slice.
    open: Vec<Bracket>,
    /// The previous token that is not trivia was `ARRAY`, or `[` or `,` inside its
    /// brackets.
    in_array: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Bracket {
    Round,
    /// `[` after `ARRAY`, whose elements cannot be slices.
    Array,
    /// An index or a slice.
    Slice,
}

/// What the first words of a statement say about `;` inside it.
#[derive(Clone, Copy, PartialEq)]
enum Head {
    Start,
    /// `CREATE`, `CREATE OR` or `CREATE OR REPLACE`.
    Create,
    /// It can have a body with `BEGIN ATOMIC … END`.
    Routine,
    /// It can have several commands in parentheses.
    Rule,
    Other,
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

/// Bytes that go on with a name. Every byte of a character outside ASCII is one,
/// so a name never ends inside a character.
pub(super) fn is_name_byte(byte: u8) -> bool {
    is_name_start(byte) || byte.is_ascii_digit() || byte == b'$'
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

fn is_line_end(byte: u8) -> bool {
    matches!(byte, b'\n' | b'\r')
}

fn is_operator(byte: u8) -> bool {
    b"~!@#^&|`?+-*/%<>=".contains(&byte)
}

impl<'a> Lexer<'a> {
    pub(super) fn new(text: &'a str, dialect: &'a Postgres) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            at: 0,
            dialect,
            head: Head::Start,
            depth: 0,
            blocks: 0,
            after_begin: false,
            open: Vec::new(),
            in_array: false,
        }
    }

    fn peek(&self, ahead: usize) -> u8 {
        self.bytes.get(self.at + ahead).copied().unwrap_or(0)
    }

    fn rest(&self) -> &'a [u8] {
        &self.bytes[self.at..]
    }

    fn skip_while(&mut self, accept: impl Fn(u8) -> bool) {
        self.at += self.rest().iter().take_while(|&&b| accept(b)).count();
    }

    /// Skips a block comment, and those inside it.
    fn comment(&mut self) -> bool {
        let mut open = 0_usize;
        while self.at < self.bytes.len() {
            if self.rest().starts_with(b"/*") {
                open += 1;
                self.at += 2;
            } else if self.rest().starts_with(b"*/") {
                open -= 1;
                self.at += 2;
                if open == 0 {
                    return true;
                }
            } else {
                self.at += 1;
            }
        }
        false
    }

    /// Skips a quoted piece, starting on its opening quote.
    fn skip_quoted(&mut self, escapes: bool) -> bool {
        let quote = self.peek(0);
        self.at += 1;
        while let Some(&byte) = self.bytes.get(self.at) {
            self.at += 1;
            if byte == b'\\' && escapes {
                // The rest of a longer character contains neither quote nor `\`.
                self.at = (self.at + 1).min(self.bytes.len());
            } else if byte == quote {
                if self.peek(0) != quote {
                    return true;
                }
                self.at += 1;
            }
        }
        false
    }

    /// Skips a text literal, starting on its opening quote. After a line break it
    /// can go on with another quote, which then follows the same rules.
    fn text_literal(&mut self, escapes: bool) -> bool {
        loop {
            if !self.skip_quoted(escapes) {
                return false;
            }
            let end = self.at;
            let mut breaks = false;
            loop {
                let start = self.at;
                self.skip_while(is_space);
                breaks |= self.bytes[start..self.at].iter().any(|&b| is_line_end(b));
                if !self.rest().starts_with(b"--") {
                    break;
                }
                self.skip_while(|b| !is_line_end(b));
            }
            if !breaks || self.peek(0) != b'\'' {
                self.at = end;
                return true;
            }
        }
    }

    /// `$$ … $$` or `$tag$ … $tag$`.
    fn dollar_quote(&mut self) -> Option<bool> {
        let tag = self.rest()[1..].iter().take_while(|&&b| b != b'$' && is_name_byte(b)).count();
        if self.peek(1 + tag) != b'$' || self.peek(1).is_ascii_digit() {
            return None;
        }
        let quote = &self.text[self.at..self.at + tag + 2];
        self.at += quote.len();
        // Both ends of the slice are at a `$`, or at an end of the text.
        let found = self.text[self.at..].find(quote);
        self.at = found.map_or(self.bytes.len(), |found| self.at + found + quote.len());
        Some(found.is_some())
    }

    fn number(&mut self) {
        let radix: Option<fn(u8) -> bool> = match self.rest() {
            [b'0', b'x' | b'X', ..] => Some(|b| b.is_ascii_hexdigit() || b == b'_'),
            [b'0', b'o' | b'O' | b'b' | b'B', ..] => Some(|b| b.is_ascii_digit() || b == b'_'),
            _ => None,
        };
        if let Some(digit) = radix
            && digit(self.peek(2))
        {
            self.at += 2;
            return self.skip_while(digit);
        }
        let digits = |b: u8| b.is_ascii_digit() || b == b'_';
        self.skip_while(digits);
        // `1..10` is a range in PL/pgSQL.
        if self.peek(0) == b'.' && self.peek(1) != b'.' {
            self.at += 1;
            self.skip_while(digits);
        }
        let sign = usize::from(matches!(self.peek(1), b'+' | b'-'));
        if matches!(self.peek(0), b'e' | b'E') && self.peek(1 + sign).is_ascii_digit() {
            self.at += 1 + sign;
            self.skip_while(digits);
        }
    }

    fn operator(&mut self) {
        let mut length = self.rest().iter().take_while(|&&b| is_operator(b)).count();
        // A comment ends it.
        for at in 1..length {
            if matches!(&self.rest()[at..], [b'-', b'-', ..] | [b'/', b'*', ..]) {
                length = at;
                break;
            }
        }
        // `a=-1`: a sign at the end belongs to it only next to unusual symbols.
        let found = &self.rest()[..length];
        if !found.iter().any(|b| b"~!@#^&|`?%".contains(b)) {
            while length > 1 && matches!(found[length - 1], b'+' | b'-') {
                length -= 1;
            }
        }
        self.at += length;
    }

    /// `:name`, unless it touches something before it or could be the end of a
    /// slice (PAR-2).
    fn named_placeholder(&mut self) -> bool {
        let before = self.at.checked_sub(1).map_or(b' ', |at| self.bytes[at]);
        let length = placeholder_length(self.rest());
        let found = length > 0
            && !is_name_byte(before)
            && !b"'\"):.]".contains(&before)
            && self.open.last() != Some(&Bracket::Slice);
        self.at += if found { length } else { 0 };
        found
    }

    /// Follows the brackets.
    fn follow_brackets(&mut self, byte: u8) {
        match byte {
            b'(' => self.open.push(Bracket::Round),
            b'[' => {
                self.open.push(if self.in_array { Bracket::Array } else { Bracket::Slice });
            }
            b')' | b']' => {
                self.open.pop();
            }
            _ => {}
        }
    }

    /// Follows the words that decide whether a `;` ends the statement.
    fn follow(&mut self, word: &str) {
        let is = |keyword: &str| word.eq_ignore_ascii_case(keyword);
        self.head = match self.head {
            Head::Start if is("CREATE") => Head::Create,
            Head::Create if is("OR") || is("REPLACE") => Head::Create,
            Head::Create if is("FUNCTION") || is("PROCEDURE") => Head::Routine,
            Head::Create if is("RULE") => Head::Rule,
            Head::Start | Head::Create => Head::Other,
            other => other,
        };
        if self.head == Head::Routine {
            if (is("ATOMIC") && self.after_begin) || (is("CASE") && self.blocks > 0) {
                self.blocks += 1;
            } else if is("END") {
                self.blocks = self.blocks.saturating_sub(1);
            }
        }
        self.after_begin = is("BEGIN");
    }

    fn scan(&mut self) -> (TokenKind, bool) {
        let byte = self.peek(0);
        let quoted_after = |at: usize| self.peek(at) == b'\'';
        match byte {
            _ if is_space(byte) => {
                self.skip_while(is_space);
                (TokenKind::Whitespace, true)
            }
            b'-' if self.peek(1) == b'-' => {
                self.skip_while(|b| !is_line_end(b));
                (TokenKind::Comment, true)
            }
            b'/' if self.peek(1) == b'*' => (TokenKind::Comment, self.comment()),
            b'\'' => (TokenKind::Text, self.text_literal(self.dialect.backslash_escapes)),
            b'"' => (TokenKind::QuotedName, self.skip_quoted(false)),
            b'e' | b'E' if quoted_after(1) => {
                self.at += 1;
                (TokenKind::Text, self.text_literal(true))
            }
            b'b' | b'B' | b'x' | b'X' if quoted_after(1) => {
                self.at += 1;
                (TokenKind::Number, self.text_literal(false))
            }
            b'u' | b'U' if self.peek(1) == b'&' && quoted_after(2) => {
                self.at += 2;
                (TokenKind::Text, self.text_literal(false))
            }
            b'u' | b'U' if self.peek(1) == b'&' && self.peek(2) == b'"' => {
                self.at += 2;
                (TokenKind::QuotedName, self.skip_quoted(false))
            }
            b'$' if self.peek(1).is_ascii_digit() => {
                self.at += 1;
                self.skip_while(|b| b.is_ascii_digit());
                (TokenKind::Placeholder, true)
            }
            b'$' => match self.dollar_quote() {
                Some(closed) => (TokenKind::Text, closed),
                None => {
                    self.at += 1;
                    (TokenKind::Unknown, true)
                }
            },
            b'0'..=b'9' => {
                self.number();
                (TokenKind::Number, true)
            }
            b'.' if self.peek(1) == b'.' => {
                self.at += 2;
                (TokenKind::Operator, true)
            }
            b'.' if self.peek(1).is_ascii_digit() => {
                self.number();
                (TokenKind::Number, true)
            }
            b';' => {
                self.at += 1;
                let inside = self.blocks > 0 || (self.head == Head::Rule && self.depth > 0);
                (if inside { TokenKind::Punctuation } else { TokenKind::Delimiter }, true)
            }
            b'(' | b')' | b'[' | b']' | b',' | b'.' => {
                self.at += 1;
                self.follow_brackets(byte);
                match byte {
                    b'(' => self.depth += 1,
                    b')' => self.depth = self.depth.saturating_sub(1),
                    _ => {}
                }
                (TokenKind::Punctuation, true)
            }
            b':' if self.named_placeholder() => (TokenKind::Placeholder, true),
            b':' => {
                self.at += if matches!(self.peek(1), b':' | b'=') { 2 } else { 1 };
                (TokenKind::Operator, true)
            }
            _ if is_operator(byte) => {
                self.operator();
                (TokenKind::Operator, true)
            }
            _ if is_name_start(byte) => {
                let start = self.at;
                self.skip_while(is_name_byte);
                let word = &self.text[start..self.at];
                self.follow(word);
                let reserved = words::is_reserved(word, self.dialect.version);
                (if reserved { TokenKind::ReservedWord } else { TokenKind::Word }, true)
            }
            _ => {
                self.at += 1;
                (TokenKind::Unknown, true)
            }
        }
    }
}

impl Iterator for Lexer<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        if self.at == self.bytes.len() {
            return None;
        }
        let start = self.at;
        let (kind, closed) = self.scan();
        debug_assert!(self.at > start, "every token has a length");
        let token = Token { kind, span: Span::new(start, self.at), closed };
        if kind == TokenKind::Delimiter {
            (self.head, self.depth, self.blocks) = (Head::Start, 0, 0);
            self.open.clear();
            self.after_begin = false;
        } else if !token.is_trivia() && kind != TokenKind::Word && kind != TokenKind::ReservedWord {
            self.after_begin = false;
            if self.head == Head::Start {
                self.head = Head::Other;
            }
        }
        if !token.is_trivia() {
            let piece = &self.text[start..self.at];
            self.in_array = (kind == TokenKind::ReservedWord
                && piece.eq_ignore_ascii_case("ARRAY"))
                || (self.open.last() == Some(&Bracket::Array) && matches!(piece, "[" | ","));
        }
        Some(token)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use raptor_catalog::ServerSettings;

    use super::*;
    use crate::Language;
    use TokenKind::*;

    fn old() -> Postgres {
        Postgres::new(&ServerSettings {
            sql_modes: vec!["BACKSLASH_ESCAPES".into()],
            ..ServerSettings::default()
        })
    }

    fn cut<'a>(text: &'a str, dialect: &Postgres) -> Vec<(TokenKind, &'a str)> {
        let tokens = dialect.tokens(text).into_iter().filter(|t| t.kind != Whitespace);
        tokens.map(|t| (t.kind, &text[t.span.range()])).collect()
    }

    #[test]
    fn texts_end_where_the_server_ends_them() {
        let new = Postgres::default();
        for (text, dialect) in [
            (r"'a''b'", &new),
            (r"'a\'", &new),
            (r"'a\'b'", &old()),
            (r"E'a\'b'", &new),
            (r"e'a\\'", &new),
            ("$$ it's; $a$ $$", &new),
            ("$a$ $$ ; $b$ $a$", &new),
            ("$größe$ x $größe$", &new),
            (r"U&'d\0061t'", &new),
            // It goes on after a line break, with the rules of its start.
            ("E'a'\n  'b\\'c'", &new),
            ("'a' -- why\n 'b'", &new),
        ] {
            assert_eq!(cut(text, dialect), [(Text, text)], "{text}");
        }
        assert_eq!(cut("'a' 'b'", &new).len(), 2);
        assert_eq!(cut("'a'\n-- b", &new), [(Text, "'a'"), (Comment, "-- b")]);
        assert!(!new.tokens("$a$ x $b$")[0].closed);
    }

    #[test]
    fn comments_nest_and_a_line_ends_at_a_carriage_return() {
        let new = Postgres::default();
        assert_eq!(cut("/* a /* b */ ; */ x", &new)[1], (Word, "x"));
        assert!(!new.tokens("/* a /* b */")[0].closed);
        assert_eq!(cut("--a\rDELETE", &new), [(Comment, "--a"), (Word, "DELETE")]);
        assert_eq!(cut("1--1", &new), [(Number, "1"), (Comment, "--1")]);
    }

    #[test]
    fn operators_follow_the_rules_for_signs_and_comments() {
        let new = Postgres::default();
        let symbols = |text| cut(text, &new).into_iter().map(|t| t.1).collect::<Vec<_>>();
        assert_eq!(symbols("a=-1"), ["a", "=", "-", "1"]);
        assert_eq!(symbols("a@-1"), ["a", "@-", "1"]);
        assert_eq!(symbols("a*/*x*/b"), ["a", "*", "/*x*/", "b"]);
        assert_eq!(symbols("a->>'b'::int[]"), ["a", "->>", "'b'", "::", "int", "[", "]"]);
        assert_eq!(symbols("a ?| b, c := $1"), ["a", "?|", "b", ",", "c", ":=", "$1"]);
        assert_eq!(cut("a ? b", &new)[1].0, Operator);
    }

    #[test]
    fn numbers_and_names() {
        let new = Postgres::default();
        for text in ["1", "1.5", ".5", "1.", "1e5", "1.5E-3", "0x1F", "1_000", "x'1F'", "B'01'"] {
            assert_eq!(cut(text, &new), [(Number, text)], "{text}");
        }
        for (text, kind) in [("größe", Word), ("a$$b", Word), ("\"a\"\"b\"", QuotedName)] {
            assert_eq!(cut(text, &new), [(kind, text)], "{text}");
        }
        assert_eq!(cut("U&\"d\"", &new), [(QuotedName, "U&\"d\"")]);
        assert_eq!(cut("1..2", &new).len(), 3);
    }

    proptest! {
        #[test]
        fn tokens_cover_any_text(text in "[a-e$'\"\\\\/*;ü\n\r (),.:&uUeEbB0-9_-]{0,60}|.{0,40}") {
            for dialect in [Postgres::default(), old()] {
                let mut end = 0;
                for token in dialect.tokens(&text) {
                    prop_assert_eq!(token.span.start, end);
                    prop_assert!(token.span.end > end && text.is_char_boundary(token.span.end));
                    end = token.span.end;
                }
                prop_assert_eq!(end, text.len());
            }
        }
    }
}
