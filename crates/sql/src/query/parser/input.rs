//! Prepares the statement at the cursor for the parser.

use std::borrow::Cow;

use crate::{
    Span, Token, TokenKind,
    query::{Dialect, Grammar},
    split::split_tokens,
};

/// The most a statement may nest (CMP-2).
pub(in crate::query) const MAX_DEPTH: usize = 128;
/// The longest statement that is parsed, in bytes (CMP-2).
pub(in crate::query) const MAX_LENGTH: usize = 1_000_000;

/// The word at the cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::query) struct Typed {
    /// All of it, with quotes. Empty between words.
    pub replace: Span,
    /// The part before the cursor, without quotes.
    pub prefix: String,
    /// It starts with a quote.
    pub quoted: bool,
}

/// A statement without spaces and comments.
#[derive(Debug, Default)]
pub(in crate::query) struct Input {
    pub tokens: Vec<Token>,
    /// The token at the cursor. It has no length if the cursor is between words.
    pub cursor: Option<usize>,
    /// Where the name starts that a definition is wanted for. Unlike the cursor, it
    /// changes nothing about how the statement is read.
    pub asked: Option<usize>,
    pub typed: Typed,
    pub grammar: Grammar,
    /// Past the limits, so not to be parsed.
    pub too_large: bool,
}

/// The statement around `cursor`. None if nothing can be completed there, as in
/// a string or a comment.
pub(in crate::query) fn at_cursor(
    text: &str,
    cursor: usize,
    dialect: &dyn Dialect,
) -> Option<Input> {
    let cursor = text.floor_char_boundary(cursor);
    let mut tokens: Vec<_> = dialect.tokens(text);

    // The token that ends at the cursor or contains it.
    let left = tokens.partition_point(|t| t.span.start < cursor).checked_sub(1);
    let mut typed = Typed { replace: Span::new(cursor, cursor), ..Typed::default() };
    let mut word = None;
    if let Some(at) = left {
        let token = tokens[at];
        let inside = cursor < token.span.end || !token.closed;
        let piece = &text[token.span.range()];
        match token.kind {
            TokenKind::Word | TokenKind::ReservedWord => {
                typed.replace = token.span;
                typed.prefix = text[token.span.start..cursor].to_owned();
                word = Some(token.span.start);
            }
            TokenKind::QuotedName => {
                if !token.closed {
                    // Reads the rest of the text as if the quote were closed.
                    let rest = text.as_bytes()[cursor..].iter();
                    let end = cursor + rest.take_while(|&&b| dialect.is_name_byte(b)).count();
                    tokens[at].span.end = end;
                    let rest = dialect.tokens(&text[end..]).into_iter().map(|mut t| {
                        t.span = Span::new(t.span.start + end, t.span.end + end);
                        t
                    });
                    tokens.extend(rest);
                }
                let quoted = Span::new(token.span.start, cursor);
                typed.replace = tokens[at].span;
                typed.prefix = unquote(&text[quoted.range()]).into_owned();
                typed.quoted = true;
                word = Some(token.span.start);
            }
            TokenKind::Number | TokenKind::Variable | TokenKind::ClientCommand => return None,
            // Its name is the user's own. A `?` ends where it begins.
            TokenKind::Placeholder if piece != "?" => return None,
            TokenKind::Comment if inside || !piece.starts_with("/*") => return None,
            TokenKind::Whitespace => {}
            _ if inside => return None,
            _ => {}
        }
    }

    let statements = split_tokens(text.len(), tokens.iter().copied());
    let after_delimiter = left.is_some_and(|at| tokens[at].kind == TokenKind::Delimiter);
    let extent = statements.iter().map(|s| s.extent).find(|extent| {
        cursor < extent.end || (cursor == text.len() && extent.end == cursor && !after_delimiter)
    });
    // Past the last statement, or before the first one's extent ends.
    let extent = extent.unwrap_or(Span::new(text.len(), text.len()));
    let mut input = of_extent(text, &tokens, extent, dialect.grammar());
    let index = input.tokens.partition_point(|t| t.span.start < word.unwrap_or(cursor));
    if word.is_none() {
        let hole = Token { kind: TokenKind::Word, span: Span::new(cursor, cursor), closed: true };
        input.tokens.insert(index, hole);
    }
    input.cursor = Some(index);
    input.typed = typed;
    Some(input)
}

/// A whole statement, without a cursor.
pub(in crate::query) fn whole(
    text: &str,
    tokens: &[Token],
    extent: Span,
    grammar: Grammar,
) -> Input {
    of_extent(text, tokens, extent, grammar)
}

/// The tokens of one statement that matter.
fn of_extent(text: &str, tokens: &[Token], extent: Span, grammar: Grammar) -> Input {
    let start = tokens.partition_point(|t| t.span.start < extent.start);
    let end = tokens.partition_point(|t| t.span.start < extent.end);
    let mut tokens: Vec<_> = tokens[start..end]
        .iter()
        .filter(|t| {
            !t.is_trivia()
                && !matches!(
                    t.kind,
                    TokenKind::Delimiter
                        | TokenKind::ClientCommand
                        | TokenKind::ExecutableCommentStart
                        | TokenKind::ExecutableCommentEnd
                )
        })
        .copied()
        .collect();
    if grammar == Grammar::Postgres {
        reserve(text, &mut tokens);
    }
    let length = match (tokens.first(), tokens.last()) {
        (Some(first), Some(last)) => last.span.end - first.span.start,
        _ => 0,
    };
    Input { too_large: length > MAX_LENGTH, tokens, grammar, ..Input::default() }
}

/// Marks words as reserved where PostgreSQL reads them as keywords, although they
/// can be names elsewhere. The parser then treats them as it does for MySQL.
fn reserve(text: &str, tokens: &mut [Token]) {
    for at in 0..tokens.len() {
        if tokens[at].kind != TokenKind::Word {
            continue;
        }
        let piece = |at: usize| tokens.get(at).map_or("", |t| &text[t.span.range()]);
        let kind = |at: usize| tokens.get(at).map(|t| t.kind);
        let is = |at: usize, words: &[&str]| {
            matches!(kind(at), Some(TokenKind::Word | TokenKind::ReservedWord))
                && words.iter().any(|w| piece(at).eq_ignore_ascii_case(w))
        };
        let before = at.checked_sub(1);
        let after = |symbols: &[&str]| before.is_some_and(|b| symbols.contains(&piece(b)));
        let after_word = |words: &[&str]| before.is_some_and(|b| is(b, words));
        let named = before
            .is_some_and(|b| matches!(kind(b), Some(TokenKind::Word | TokenKind::QuotedName)));
        // `x.set`, `set = 1` and `set, b` are names.
        let is_part = after(&["."])
            || matches!(piece(at + 1), "." | "," | ")")
            || kind(at + 1) == Some(TokenKind::Operator);
        let keyword = if is(at, &["OVER", "FILTER"]) {
            after(&[")"]) && (piece(at + 1) == "(" || is(at, &["OVER"]))
        } else if is(at, &["PARTITION"]) {
            after(&["("]) || named
        } else if is(at, &["BY"]) {
            after_word(&["GROUP", "ORDER", "PARTITION"])
        } else if is(at, &["EXISTS"]) {
            piece(at + 1) == "("
        } else if is(at, &["BETWEEN"]) {
            !is_part
                && before
                    .is_some_and(|b| kind(b) != Some(TokenKind::Punctuation) || after(&[")", "]"]))
        } else if is(at, &["VALUES"]) {
            piece(at + 1) == "(" || (!is_part && (named || after(&[")", "("])))
        } else if is(at, &["SET"]) {
            !is_part && (named || after(&[")", "*"]) || after_word(&["UPDATE"]))
        } else {
            false
        };
        if keyword {
            tokens[at].kind = TokenKind::ReservedWord;
        }
    }
}

/// For each token that opens a parenthesis, the one that closes it. One that closes
/// nothing refers to itself. None if they and brackets nest too deeply.
pub(super) fn match_parentheses(text: &str, tokens: &[Token]) -> Option<Vec<Option<usize>>> {
    let mut close = vec![None; tokens.len()];
    let mut open = Vec::new();
    let mut brackets = 0_usize;
    for (at, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Punctuation {
            continue;
        }
        match &text[token.span.range()] {
            "(" | "[" if open.len() + brackets >= MAX_DEPTH => return None,
            "[" => brackets += 1,
            "]" => brackets = brackets.saturating_sub(1),
            "(" => open.push(at),
            ")" => close[open.pop().unwrap_or(at)] = Some(at),
            _ => {}
        }
    }
    Some(close)
}

/// A name or text without its quotes. Accepts a missing closing quote.
pub(in crate::query) fn unquote(piece: &str) -> Cow<'_, str> {
    let Some(quote) = piece.chars().next().filter(|c| matches!(c, '`' | '"' | '\'')) else {
        return Cow::Borrowed(piece);
    };
    let inner = &piece[1..];
    // An odd number of quotes at the end: the last one closes.
    let closing = inner.len() - inner.trim_end_matches(quote).len();
    let inner = if closing % 2 == 1 { &inner[..inner.len() - 1] } else { inner };
    if inner.contains(quote) {
        Cow::Owned(inner.replace(&format!("{quote}{quote}"), &quote.to_string()))
    } else {
        Cow::Borrowed(inner)
    }
}
