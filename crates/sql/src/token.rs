use serde::{Deserialize, Serialize};

use crate::Span;

/// What a token is. Enough for highlighting and for the parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TokenKind {
    /// Spaces, tabs and line breaks.
    Whitespace,
    /// A comment the server ignores.
    Comment,
    /// The opening of a comment whose content the server runs, and its version.
    ExecutableCommentStart,
    /// The end of such a comment.
    ExecutableCommentEnd,
    /// A word that cannot be a name without quotes in this server version.
    ReservedWord,
    /// Any other unquoted word: a name, function or non-reserved keyword.
    Word,
    /// A name in quotes.
    QuotedName,
    /// A text literal. A prefix such as `N` or `_utf8mb4` is a token of its own.
    Text,
    /// A number, including hexadecimal and binary literals.
    Number,
    /// A user or system variable, such as `@total` or `@@sql_mode`.
    Variable,
    /// A parameter marker.
    Placeholder,
    /// An operator.
    Operator,
    /// `(`, `)`, `,`, `.`, or a `;` while another delimiter is set.
    Punctuation,
    /// The current statement delimiter.
    Delimiter,
    /// A line for the client that is never sent to the server, such as `DELIMITER //`.
    ClientCommand,
    /// A character that no rule accepts.
    Unknown,
}

/// A piece of the text. Tokens touch, so together they cover all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Token {
    /// What it is.
    pub kind: TokenKind,
    /// Where it is.
    pub span: Span,
    /// False for a string, comment or quoted name that runs to the end of the text.
    pub closed: bool,
}

impl Token {
    /// Whether the server and the parser skip it.
    pub fn is_trivia(self) -> bool {
        matches!(self.kind, TokenKind::Whitespace | TokenKind::Comment)
    }
}
