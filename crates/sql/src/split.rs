use crate::{Span, StatementSpan, Token, TokenKind};

/// Finds the statements in a text of `length` bytes that is already cut into tokens.
pub(crate) fn split_tokens(
    length: usize,
    tokens: impl Iterator<Item = Token>,
) -> Vec<StatementSpan> {
    let mut statements = Vec::new();
    let mut start = 0;
    let mut content = None::<Span>;
    for token in tokens {
        let ends = match token.kind {
            TokenKind::Delimiter => Some(token.span.end),
            // Not part of any statement, so the one before ends without it.
            TokenKind::ClientCommand => Some(token.span.start),
            _ => None,
        };
        if let Some(end) = ends {
            if let Some(found) = content.take() {
                statements.push(StatementSpan { text: found, extent: Span::new(start, end) });
                start = end;
            }
        } else if !token.is_trivia() {
            let first = content.map_or(token.span.start, |c| c.start);
            content = Some(Span::new(first, token.span.end));
        }
    }
    if let Some(found) = content {
        statements.push(StatementSpan { text: found, extent: Span::new(start, length) });
    }
    statements
}
