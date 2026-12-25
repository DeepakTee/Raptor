//! Prepares the statement at the cursor for the parser.

use std::borrow::Cow;

use crate::{
    Span, Token, TokenKind,
    mysql::{
        MySql,
        lexer::{Lexer, is_name_byte},
        split::split_tokens,
    },
};

/// The most a statement may nest (CMP-2).
pub(in crate::mysql) const MAX_DEPTH: usize = 128;
/// The longest statement that is parsed, in bytes (CMP-2).
pub(in crate::mysql) const MAX_LENGTH: usize = 1_000_000;

/// The word at the cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::mysql) struct Typed {
    /// All of it, with quotes. Empty between words.
    pub replace: Span,
    /// The part before the cursor, without quotes.
    pub prefix: String,
    /// It starts with a quote.
    pub quoted: bool,
}

/// A statement without spaces and comments.
#[derive(Debug, Default)]
pub(in crate::mysql) struct Input {
    pub tokens: Vec<Token>,
    /// The token at the cursor. It has no length if the cursor is between words.
    pub cursor: Option<usize>,
    pub typed: Typed,
    /// Past the limits, so not to be parsed.
    pub too_large: bool,
}

/// The statement around `cursor`. None if nothing can be completed there, as in
/// a string or a comment.
pub(in crate::mysql) fn at_cursor(text: &str, cursor: usize, dialect: &MySql) -> Option<Input> {
    let cursor = text.floor_char_boundary(cursor);
    let mut tokens: Vec<_> = Lexer::new(text, dialect).collect();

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
                    let end = cursor + rest.take_while(|&&b| is_name_byte(b)).count();
                    tokens[at].span.end = end;
                    let rest = Lexer::new(&text[end..], dialect).map(|mut t| {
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
    let mut input = of_extent(&tokens, extent);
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
pub(in crate::mysql) fn whole(tokens: &[Token], extent: Span) -> Input {
    of_extent(tokens, extent)
}

/// The tokens of one statement that matter.
fn of_extent(tokens: &[Token], extent: Span) -> Input {
    let start = tokens.partition_point(|t| t.span.start < extent.start);
    let end = tokens.partition_point(|t| t.span.start < extent.end);
    let tokens: Vec<_> = tokens[start..end]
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
    let length = match (tokens.first(), tokens.last()) {
        (Some(first), Some(last)) => last.span.end - first.span.start,
        _ => 0,
    };
    Input { too_large: length > MAX_LENGTH, tokens, ..Input::default() }
}

/// For each token that opens a parenthesis, the one that closes it. One that closes
/// nothing refers to itself. None if they nest too deeply.
pub(super) fn match_parentheses(text: &str, tokens: &[Token]) -> Option<Vec<Option<usize>>> {
    let mut close = vec![None; tokens.len()];
    let mut open = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Punctuation {
            continue;
        }
        match &text[token.span.range()] {
            "(" if open.len() == MAX_DEPTH => return None,
            "(" => open.push(at),
            ")" => close[open.pop().unwrap_or(at)] = Some(at),
            _ => {}
        }
    }
    Some(close)
}

/// A name or text without its quotes. Accepts a missing closing quote.
pub(in crate::mysql) fn unquote(piece: &str) -> Cow<'_, str> {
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
