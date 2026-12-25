//! Quotes names and values.

use super::words;

/// Adds quotes if the name needs them, as `quote_ident` of the server does.
pub(super) fn quote_name(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        // For any version: the text may be used on another server.
        && !words::is_keyword(name);
    if plain { name.to_owned() } else { in_quotes(name) }
}

/// Adds quotes whether or not the name needs them.
pub(super) fn in_quotes(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Writes text as a literal that means the same whatever the server's settings.
pub(super) fn quote_text(text: &str) -> String {
    let doubled = text.replace('\'', "''");
    if doubled.contains('\\') {
        format!("E'{}'", doubled.replace('\\', "\\\\"))
    } else {
        format!("'{doubled}'")
    }
}

pub(super) fn quote_bytes(bytes: &[u8]) -> String {
    let mut literal = String::with_capacity(bytes.len() * 2 + 14);
    literal.push_str("E'\\\\x");
    for byte in bytes {
        let _ = std::fmt::Write::write_fmt(&mut literal, format_args!("{byte:02x}"));
    }
    literal.push_str("'::bytea");
    literal
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use raptor_catalog::ServerSettings;

    use crate::{Language, TokenKind, postgres::Postgres};

    #[test]
    fn only_names_that_need_quotes_get_them() {
        for (name, expected) in [
            ("customers", "customers"),
            ("_a1", "_a1"),
            ("Customers", "\"Customers\""),
            ("group", "\"group\""),
            ("status", "status"),
            ("position", "\"position\""),
            ("größe", "\"größe\""),
            ("two words", "\"two words\""),
            ("a\"b", "\"a\"\"b\""),
            ("1a", "\"1a\""),
            ("", "\"\""),
        ] {
            assert_eq!(Postgres::default().quote_name(name), expected);
        }
    }

    #[test]
    fn bytes_are_written_in_hexadecimal() {
        assert_eq!(Postgres::default().quote_bytes(&[0, 255]), r"E'\\x00ff'::bytea");
    }

    proptest! {
        #[test]
        fn a_literal_is_one_token_under_every_setting(text in "[a'\\\\\n\";-]{0,12}|.{0,20}") {
            let modes = vec!["BACKSLASH_ESCAPES".into()];
            let old = Postgres::new(&ServerSettings { sql_modes: modes, ..Default::default() });
            for dialect in [Postgres::default(), old] {
                for (quoted, kind) in [
                    (dialect.quote_text(&text), TokenKind::Text),
                    (format!("\"{}\"", text.replace('"', "\"\"")), TokenKind::QuotedName),
                ] {
                    let tokens = dialect.tokens(&quoted);
                    prop_assert_eq!(tokens.len(), 1, "{}", quoted);
                    prop_assert!(tokens[0].closed && tokens[0].kind == kind);
                }
            }
        }
    }
}
