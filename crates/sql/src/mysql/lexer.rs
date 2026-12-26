//! Cuts text into tokens. They touch and cover every byte, whatever the text.

use super::{MySql, words};
use crate::{Span, Token, TokenKind, placeholder::placeholder_length};

/// Iterates over the tokens of a text.
pub(super) struct Lexer<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    dialect: &'a MySql,
    /// The current delimiter. `DELIMITER` lines change it.
    delimiter: &'a str,
    /// Inside a comment whose content the server runs.
    in_executable_comment: bool,
    /// Nothing but trivia since the last delimiter.
    at_statement_start: bool,
    /// Nothing but spaces since the last line break.
    at_line_start: bool,
    /// The previous token was a name, and touches this one.
    after_name: bool,
    /// The previous token was the `.` of a qualified name, and touches this one.
    after_qualifier: bool,
}

/// Bytes MySQL accepts in a name without quotes. Every byte of a character
/// outside ASCII is one, so a name never ends inside a character.
pub(super) fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || byte >= 0x80
}

/// Spaces as MySQL sees them. A non-breaking space is part of a name.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

impl<'a> Lexer<'a> {
    pub(super) fn new(text: &'a str, dialect: &'a MySql) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            at: 0,
            dialect,
            delimiter: ";",
            in_executable_comment: false,
            at_statement_start: true,
            at_line_start: true,
            after_name: false,
            after_qualifier: false,
        }
    }

    fn peek(&self, ahead: usize) -> u8 {
        self.bytes.get(self.at + ahead).copied().unwrap_or(0)
    }

    fn rest(&self) -> &'a [u8] {
        &self.bytes[self.at..]
    }

    /// Whether a delimiter is next. Inside an executable comment none counts.
    fn at_delimiter(&self) -> bool {
        !self.in_executable_comment && self.rest().starts_with(self.delimiter.as_bytes())
    }

    fn skip_while(&mut self, accept: impl Fn(u8) -> bool) {
        self.at += self.rest().iter().take_while(|&&b| accept(b)).count();
    }

    /// Skips name bytes. Stops at a delimiter such as `$$`, which is made of
    /// them, but not inside a word at one made of letters.
    fn skip_name(&mut self) {
        let symbol = self
            .delimiter
            .bytes()
            .next()
            .is_some_and(|b| is_name_byte(b) && !b.is_ascii_alphanumeric() && b != b'_');
        if symbol {
            while self.at < self.bytes.len() && is_name_byte(self.peek(0)) && !self.at_delimiter() {
                self.at += 1;
            }
        } else {
            self.skip_while(is_name_byte);
        }
    }

    /// Skips to just after `end`. Returns false if the text ends first.
    fn skip_past(&mut self, end: &str) -> bool {
        // Both ends of the slice are between characters: `end` is ASCII or came
        // from the text, and so is what precedes it.
        match self.text[self.at..].find(end) {
            Some(found) => {
                self.at += found + end.len();
                true
            }
            None => {
                self.at = self.bytes.len();
                false
            }
        }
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
        // An escape may have stopped inside a character only before more bytes,
        // so the end of the text is always between characters.
        false
    }

    fn comment(&mut self) -> (TokenKind, bool) {
        if self.peek(2) != b'!' {
            self.at += 2;
            return (TokenKind::Comment, self.skip_past("*/"));
        }
        let digits = self.rest()[3..].iter().take(6).take_while(|b| b.is_ascii_digit()).count();
        let six = digits == 6 && self.bytes.get(self.at + 9).is_none_or(|&b| is_space(b));
        let digits = match digits {
            6 if six => 6,
            5 | 6 => 5,
            _ => 0, // the manual and the server disagree on 1 to 4: see `classify`
        };
        let needed: u32 = self.text[self.at + 3..self.at + 3 + digits].parse().unwrap_or(0);
        let v = self.dialect.version;
        let have = u32::from(v.major) * 10_000 + u32::from(v.minor) * 100 + u32::from(v.patch);
        self.at += 3 + digits;
        if needed <= have {
            self.in_executable_comment = true;
            return (TokenKind::ExecutableCommentStart, true);
        }
        // Too new for this server, which skips it and one level of comments inside.
        loop {
            let end = self.text[self.at..].find("*/");
            let inner = self.text[self.at..].find("/*");
            match (end, inner) {
                (Some(end), Some(inner)) if inner < end => {
                    self.at += inner + 2;
                    if !self.skip_past("*/") {
                        return (TokenKind::Comment, false);
                    }
                }
                _ => return (TokenKind::Comment, self.skip_past("*/")),
            }
        }
    }

    /// A `DELIMITER` line, which only the client reads. Its argument becomes the
    /// new delimiter.
    fn client_command(&mut self) -> bool {
        const NAME: &[u8] = b"DELIMITER";
        let rest = self.rest();
        let named = rest.get(..NAME.len()).is_some_and(|w| w.eq_ignore_ascii_case(NAME))
            && rest.get(NAME.len()).is_none_or(|&b| is_space(b));
        if !named || self.in_executable_comment {
            return false;
        }
        let line_end = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        let mut arguments =
            self.text[self.at + NAME.len()..self.at + line_end].split_ascii_whitespace();
        let delimiter = arguments.next();
        // In the middle of a statement this could also be a column of that name,
        // so expect nothing but a usual delimiter on the line.
        let mut certain = || {
            self.at_line_start
                && arguments.next().is_none()
                && delimiter.is_some_and(|d| d.bytes().all(|b| b";/$|#%&!~^".contains(&b)))
        };
        if !self.at_statement_start && !certain() {
            return false;
        }
        if let Some(delimiter) = delimiter {
            self.delimiter = delimiter;
        }
        self.at += line_end;
        true
    }

    fn number(&mut self) -> TokenKind {
        // 0x1F and 0b01, unless more letters follow: then it is a name.
        let radix: Option<fn(u8) -> bool> = match self.rest() {
            [b'0', b'x', ..] => Some(|b| b.is_ascii_hexdigit()),
            [b'0', b'b', ..] => Some(|b| matches!(b, b'0' | b'1')),
            _ => None,
        };
        if let Some(digit) = radix {
            let start = self.at;
            self.at += 2;
            self.skip_while(digit);
            if self.at > start + 2 && !is_name_byte(self.peek(0)) {
                return TokenKind::Number;
            }
            self.at = start;
            self.skip_name();
            return TokenKind::Word;
        }
        self.skip_while(|b| b.is_ascii_digit());
        if self.peek(0) == b'.' && !self.at_delimiter() {
            self.at += 1;
            self.skip_while(|b| b.is_ascii_digit());
            self.exponent();
        } else if !self.exponent() && is_name_byte(self.peek(0)) && !self.at_delimiter() {
            self.skip_name(); // a name such as 2fa_codes
            return TokenKind::Word;
        }
        TokenKind::Number
    }

    fn exponent(&mut self) -> bool {
        if !matches!(self.peek(0), b'e' | b'E') {
            return false;
        }
        let sign = usize::from(matches!(self.peek(1), b'+' | b'-'));
        if !self.peek(1 + sign).is_ascii_digit() {
            return false;
        }
        self.at += 1 + sign;
        self.skip_while(|b| b.is_ascii_digit());
        true
    }

    /// `x'1F'` or `b'01'`.
    fn quoted_number(&mut self) -> bool {
        let digit: fn(u8) -> bool = match self.peek(0) {
            b'x' | b'X' => |b| b.is_ascii_hexdigit(),
            b'b' | b'B' => |b| matches!(b, b'0' | b'1'),
            _ => return false,
        };
        if self.peek(1) != b'\'' {
            return false;
        }
        let digits = self.rest()[2..].iter().take_while(|&&b| digit(b)).count();
        if self.peek(2 + digits) != b'\'' {
            return false;
        }
        self.at += 3 + digits;
        true
    }

    /// `$$ … $$` or `$tag$ … $tag$`, which quotes a text from version 9.
    fn dollar_quote(&mut self) -> Option<bool> {
        if self.dialect.version.major < 9 {
            return None;
        }
        let tag = self.rest()[1..]
            .iter()
            .position(|&b| b == b'$' || !is_name_byte(b))
            .filter(|&n| self.peek(1 + n) == b'$')?;
        let quote = &self.text[self.at..self.at + tag + 2];
        self.at += quote.len();
        Some(self.skip_past(quote))
    }

    /// `:name`, unless it touches something before it, as a label does (PAR-2).
    fn named_placeholder(&mut self) -> bool {
        let before = self.at.checked_sub(1).map_or(b' ', |at| self.bytes[at]);
        let length = placeholder_length(self.rest());
        let found = length > 0 && !is_name_byte(before) && !b"'\"`):?@.".contains(&before);
        self.at += if found { length } else { 0 };
        found
    }

    fn variable(&mut self) -> bool {
        self.at += 1;
        if self.peek(0) == b'@' {
            self.at += 1;
            loop {
                self.skip_name();
                if self.peek(0) != b'.' || !is_name_byte(self.peek(1)) || self.at_delimiter() {
                    return true;
                }
                self.at += 1;
            }
        }
        match self.peek(0) {
            b'\'' => self.skip_quoted(!self.dialect.plain_backslash),
            b'"' => self.skip_quoted(!self.dialect.plain_backslash && !self.dialect.ansi_quotes),
            b'`' => self.skip_quoted(false),
            _ => loop {
                self.skip_name();
                if self.peek(0) != b'.' || self.at_delimiter() {
                    return true;
                }
                self.at += 1;
            },
        }
    }

    fn operator(&mut self) -> TokenKind {
        const LONG: &[&[u8]] =
            &[b"->>", b"<=>", b"->", b"<=", b">=", b"<>", b"!=", b"<<", b">>", b"&&", b"||", b":="];
        let long = LONG.iter().find(|op| self.rest().starts_with(op));
        self.at += long.map_or(1, |op| op.len());
        TokenKind::Operator
    }

    fn scan(&mut self) -> (TokenKind, bool) {
        let after_qualifier = self.after_qualifier;
        let byte = self.peek(0);
        if is_space(byte) {
            self.skip_while(is_space);
            return (TokenKind::Whitespace, true);
        }
        if self.at_delimiter() {
            self.at += self.delimiter.len();
            return (TokenKind::Delimiter, true);
        }
        let escapes = !self.dialect.plain_backslash;
        match byte {
            b'#' => {
                self.skip_while(|b| b != b'\n');
                (TokenKind::Comment, true)
            }
            // `--1` is two minus signs and a number.
            b'-' if self.peek(1) == b'-'
                && self.bytes.get(self.at + 2).is_none_or(|&b| is_space(b) || b < 0x20) =>
            {
                self.skip_while(|b| b != b'\n');
                (TokenKind::Comment, true)
            }
            b'/' if self.peek(1) == b'*' => self.comment(),
            b'*' if self.peek(1) == b'/' && self.in_executable_comment => {
                self.at += 2;
                self.in_executable_comment = false;
                (TokenKind::ExecutableCommentEnd, true)
            }
            b'\'' => (TokenKind::Text, self.skip_quoted(escapes)),
            b'"' if self.dialect.ansi_quotes => (TokenKind::QuotedName, self.skip_quoted(false)),
            b'"' => (TokenKind::Text, self.skip_quoted(escapes)),
            b'`' => (TokenKind::QuotedName, self.skip_quoted(false)),
            b'@' => (TokenKind::Variable, self.variable()),
            b'?' => {
                self.at += 1;
                (TokenKind::Placeholder, true)
            }
            b':' if self.named_placeholder() => (TokenKind::Placeholder, true),
            // `\N` is another way to write NULL.
            b'\\' if self.peek(1) == b'N' => {
                self.at += 2;
                (TokenKind::Word, true)
            }
            b'.' if !self.after_name && self.peek(1).is_ascii_digit() => {
                self.at += 1;
                self.skip_while(|b| b.is_ascii_digit());
                self.exponent();
                (TokenKind::Number, true)
            }
            b'(' | b')' | b',' | b'.' | b';' => {
                self.at += 1;
                (TokenKind::Punctuation, true)
            }
            // After a dot, digits start a name and no word is reserved.
            _ if after_qualifier && is_name_byte(byte) => {
                self.skip_name();
                (TokenKind::Word, true)
            }
            b'0'..=b'9' => (self.number(), true),
            _ if self.quoted_number() => (TokenKind::Number, true),
            _ if is_name_byte(byte) => {
                if byte == b'$'
                    && let Some(closed) = self.dollar_quote()
                {
                    return (TokenKind::Text, closed);
                }
                let start = self.at;
                self.skip_name();
                let word = &self.text[start..self.at];
                if words::is_reserved(word, self.dialect.version) {
                    (TokenKind::ReservedWord, true)
                } else {
                    (TokenKind::Word, true)
                }
            }
            b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'!' | b'~' | b'&' | b'|'
            | b'^' | b':' | b'{' | b'}' => (self.operator(), true),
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
        let (kind, closed) =
            if self.client_command() { (TokenKind::ClientCommand, true) } else { self.scan() };
        debug_assert!(self.at > start, "every token has a length");
        if self.at == start {
            // A bug, but one that must not hang the app.
            self.at += self.text[start..].chars().next().map_or(1, char::len_utf8);
        }
        let text = &self.bytes[start..self.at];
        let token = Token { kind, span: Span::new(start, self.at), closed };
        if matches!(kind, TokenKind::Delimiter | TokenKind::ClientCommand) {
            self.at_statement_start = true;
        } else if !token.is_trivia() {
            self.at_statement_start = false;
        }
        self.at_line_start = match kind {
            TokenKind::Whitespace => self.at_line_start || text.contains(&b'\n'),
            _ => false,
        };
        self.after_qualifier = self.after_name && text == b".";
        self.after_name =
            matches!(kind, TokenKind::Word | TokenKind::ReservedWord | TokenKind::QuotedName);
        Some(token)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use raptor_catalog::{ServerSettings, ServerVersion};

    use super::*;
    use crate::Language;
    use TokenKind::*;

    pub(crate) fn dialect(version: (u16, u16, u16), modes: &[&str]) -> MySql {
        MySql::new(&ServerSettings {
            version: ServerVersion::new(version.0, version.1, version.2),
            sql_modes: modes.iter().map(|&m| m.into()).collect(),
            ..ServerSettings::default()
        })
    }

    /// Tokens other than spaces, as (kind, text).
    fn lex<'a>(text: &'a str, dialect: &MySql) -> Vec<(TokenKind, &'a str)> {
        let tokens = dialect.tokens(text).into_iter();
        tokens.filter(|t| t.kind != Whitespace).map(|t| (t.kind, &text[t.span.range()])).collect()
    }

    fn check(text: &str, expected: &[(TokenKind, &str)]) {
        assert_eq!(lex(text, &dialect((8, 4, 0), &[])), expected, "{text}");
    }

    #[test]
    fn names_and_numbers() {
        check("SELECT größe", &[(ReservedWord, "SELECT"), (Word, "größe")]);
        check("2fa_codes", &[(Word, "2fa_codes")]);
        check("1e5 1e+5 1ex", &[(Number, "1e5"), (Number, "1e+5"), (Word, "1ex")]);
        check("1.5 .5 1.", &[(Number, "1.5"), (Number, ".5"), (Number, "1.")]);
        check("0x1F 0b01 0xZ", &[(Number, "0x1F"), (Number, "0b01"), (Word, "0xZ")]);
        check("x'1F' b'01'", &[(Number, "x'1F'"), (Number, "b'01'")]);
        check("t.1a", &[(Word, "t"), (Punctuation, "."), (Word, "1a")]);
        check("t.select", &[(Word, "t"), (Punctuation, "."), (Word, "select")]);
        check("`a``b`.`c`", &[(QuotedName, "`a``b`"), (Punctuation, "."), (QuotedName, "`c`")]);
    }

    #[test]
    fn variables() {
        check(
            "@a.b @@global.sort @'x y' @`z`",
            &[
                (Variable, "@a.b"),
                (Variable, "@@global.sort"),
                (Variable, "@'x y'"),
                (Variable, "@`z`"),
            ],
        );
    }

    #[test]
    fn comments() {
        check("a--1", &[(Word, "a"), (Operator, "-"), (Operator, "-"), (Number, "1")]);
        check("a-- 1\nb", &[(Word, "a"), (Comment, "-- 1"), (Word, "b")]);
        check("a--", &[(Word, "a"), (Comment, "--")]);
        check("a#b\nc", &[(Word, "a"), (Comment, "#b"), (Word, "c")]);
        check("/*/ a */b", &[(Comment, "/*/ a */"), (Word, "b")]);
        check("/*+ hint */a", &[(Comment, "/*+ hint */"), (Word, "a")]);
    }

    #[test]
    fn executable_comments_open_only_for_new_enough_servers() {
        let parts =
            [(ExecutableCommentStart, "/*!80400"), (Word, "a"), (ExecutableCommentEnd, "*/")];
        check("/*!80400 a */", &parts);
        check("/*!80401 a */", &[(Comment, "/*!80401 a */")]);
        check("/*!90000 a /* b */ c */d", &[(Comment, "/*!90000 a /* b */ c */"), (Word, "d")]);
        check(
            "/*!080400 a */",
            &[(ExecutableCommentStart, "/*!080400"), (Word, "a"), (ExecutableCommentEnd, "*/")],
        );
        check("/*!*/", &[(ExecutableCommentStart, "/*!"), (ExecutableCommentEnd, "*/")]);
        check("a */", &[(Word, "a"), (Operator, "*"), (Operator, "/")]);
    }

    #[test]
    fn strings_follow_the_sql_mode() {
        let normal = dialect((8, 4, 0), &[]);
        let ansi = dialect((8, 4, 0), &["ANSI_QUOTES"]);
        let plain = dialect((8, 4, 0), &["NO_BACKSLASH_ESCAPES"]);
        assert_eq!(lex(r"'a\'b'", &normal), [(Text, r"'a\'b'")]);
        assert_eq!(lex(r"'a\' b", &plain), [(Text, r"'a\'"), (Word, "b")]);
        assert_eq!(lex(r#""a""#, &normal), [(Text, r#""a""#)]);
        assert_eq!(lex(r#""a\" b"#, &ansi), [(QuotedName, r#""a\""#), (Word, "b")]);
        assert_eq!(lex("'it''s'", &normal), [(Text, "'it''s'")]);
    }

    #[test]
    fn dollar_quotes_need_version_9() {
        let text = "$$ a; $$ $t$ $$ $t$";
        assert_eq!(lex(text, &dialect((9, 7, 0), &[])), [(Text, "$$ a; $$"), (Text, "$t$ $$ $t$")]);
        assert_eq!(lex("$$ a", &dialect((8, 4, 0), &[])), [(Word, "$$"), (Word, "a")]);
    }

    #[test]
    fn unfinished_pieces_run_to_the_end_and_say_so() {
        for text in ["'a", "'a\\", "`a", "\"a", "/* a", "/*!99999 a", "@'a", "'é\\"] {
            let tokens = dialect((8, 4, 0), &[]).tokens(text);
            assert_eq!(tokens.len(), 1, "{text}");
            assert!(!tokens[0].closed, "{text}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(3000))]

        #[test]
        fn tokens_cover_any_text(
            text in prop_oneof![
                ".{0,60}",
                // Pieces that open, close and escape things.
                r#"(['"`\\/*!#;$@. \n-]|/\*!|\*/|80400|DELIMITER |//|\$\$|é|a|0x|1e|SELECT ){0,30}"#,
            ],
            ansi in any::<bool>(), plain in any::<bool>(), nine in any::<bool>(),
        ) {
            let mut modes = Vec::new();
            if ansi { modes.push("ANSI_QUOTES"); }
            if plain { modes.push("NO_BACKSLASH_ESCAPES"); }
            let dialect = dialect(if nine { (9, 7, 0) } else { (8, 0, 36) }, &modes);
            let tokens = dialect.tokens(&text);
            let joined: String = tokens.iter().map(|t| &text[t.span.range()]).collect();
            prop_assert_eq!(&joined, &text);
            prop_assert!(tokens.iter().all(|t| !t.span.is_empty()));

            let mut end = 0;
            for statement in dialect.split(&text) {
                prop_assert_eq!(statement.extent.start, end);
                prop_assert!(statement.extent.start <= statement.text.start);
                prop_assert!(!statement.text.is_empty());
                prop_assert!(statement.text.end <= statement.extent.end);
                end = statement.extent.end;
                let _ = dialect.inspect(&text[statement.text.range()]);
            }
            let _ = dialect.inspect(&text);
        }
    }
}
