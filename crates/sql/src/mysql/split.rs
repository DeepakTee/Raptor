//! Finds statements, honoring `DELIMITER`.

use super::{MySql, lexer::Lexer};
use crate::{Span, StatementSpan, Token, TokenKind};

/// Cuts a document the way the `mysql` client does. A delimiter inside a string,
/// a quoted name or a comment does not count.
///
/// An unfinished string or comment runs to its next closing quote or to the end
/// of the text, as it does for the server. Guessing where it was meant to end
/// could turn part of a text into a statement and run it.
pub(super) fn split(text: &str, dialect: &MySql) -> Vec<StatementSpan> {
    split_tokens(text.len(), Lexer::new(text, dialect))
}

/// Finds the statements in a text of `length` bytes that is already cut into tokens.
pub(super) fn split_tokens(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Language;

    fn check(text: &str, expected: &[&str]) {
        let found = MySql::default().split(text);
        let found: Vec<_> = found.iter().map(|s| &text[s.text.range()]).collect();
        assert_eq!(found, expected, "{text}");
    }

    #[test]
    fn delimiters_in_strings_names_and_comments_do_not_count() {
        check("SELECT 1; SELECT 2", &["SELECT 1", "SELECT 2"]);
        check("SELECT ';', `a;b`, \"x;\"; SELECT 2", &["SELECT ';', `a;b`, \"x;\"", "SELECT 2"]);
        check("SELECT 1 -- a; b\n, 2; # x;\nSELECT 3", &["SELECT 1 -- a; b\n, 2", "SELECT 3"]);
        check(
            "SELECT /* ; */ 1; SELECT /*!80000 2 ; */",
            &["SELECT /* ; */ 1", "SELECT /*!80000 2 ; */"],
        );
        check(r"SELECT 'it\'s; x'; SELECT 2", &[r"SELECT 'it\'s; x'", "SELECT 2"]);
    }

    #[test]
    fn empty_statements_and_surrounding_comments_are_left_out() {
        check("", &[]);
        check(" ;; -- nothing\n ; ", &[]);
        check("-- first\nSELECT 1 /* end */ ;", &["SELECT 1"]);
    }

    #[test]
    fn a_broken_statement_does_not_affect_the_next() {
        check("SELEC * FORM x; SELECT c.a", &["SELEC * FORM x", "SELECT c.a"]);
        check("SELECT ((1; SELECT 2", &["SELECT ((1", "SELECT 2"]);
    }

    #[test]
    fn delimiter_lines_change_the_delimiter_and_are_not_statements() {
        let body = "CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END";
        check(&format!("DELIMITER //\n{body} //\nDELIMITER ;\nSELECT 3;"), &[body, "SELECT 3"]);
        check(&format!("delimiter $$\r\n{body}$$\r\ndelimiter ;\r\nSELECT 3"), &[body, "SELECT 3"]);
        check(&format!("DELIMITER ;;\n{body};;\nDELIMITER ;\n"), &[body]);
        check(&format!("DELIMITER go\n{body} go\nSELECT category go"), &[body, "SELECT category"]);
    }

    #[test]
    fn a_missing_delimiter_before_a_delimiter_line_does_no_harm() {
        check("SELECT 1\nDELIMITER //\nSELECT 2; //", &["SELECT 1", "SELECT 2;"]);
    }

    #[test]
    fn delimiter_can_still_be_a_name() {
        check("SELECT\ndelimiter FROM t; SELECT 2", &["SELECT\ndelimiter FROM t", "SELECT 2"]);
        check("SELECT delimiter; SELECT 2", &["SELECT delimiter", "SELECT 2"]);
        check("DELIMITER\nSELECT 1; SELECT 2", &["SELECT 1", "SELECT 2"]);
    }

    #[test]
    fn extents_meet_at_the_delimiter() {
        let found = MySql::default().split("SELECT 1 ; SELECT 2 ");
        assert_eq!(found[0].extent, Span::new(0, 10));
        assert_eq!(found[1].extent, Span::new(10, 20));
    }
}
