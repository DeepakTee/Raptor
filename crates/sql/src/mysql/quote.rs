//! Name quoting.

use super::{MySql, lexer::is_name_byte, words::is_reserved};

/// Adds backticks if the name needs them.
pub(super) fn quote_name(name: &str, dialect: &MySql) -> String {
    let plain = name.bytes().all(is_name_byte)
        // Characters past U+FFFF are not allowed even in quotes; leave the error
        // to the server. A leading digit can read as a number, as in 1e5.
        && name.chars().all(|c| c <= '\u{ffff}')
        && name.starts_with(|c: char| !c.is_ascii_digit() && c != '$')
        && !is_reserved(name, dialect.version);
    if plain { name.to_owned() } else { in_backticks(name) }
}

/// Adds backticks whether or not the name needs them.
pub(super) fn in_backticks(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::{Language, TokenKind};

    #[test]
    fn only_names_that_need_quotes_get_them() {
        for (name, expected) in [
            ("customers", "customers"),
            ("größe", "größe"),
            ("status", "status"),
            ("group", "`group`"),
            ("Order", "`Order`"),
            ("two words", "`two words`"),
            ("a-b", "`a-b`"),
            ("a`b", "`a``b`"),
            ("1e5", "`1e5`"),
            ("", "``"),
        ] {
            assert_eq!(MySql::default().quote_name(name), expected);
        }
    }

    proptest! {
        #[test]
        fn a_quoted_name_is_always_one_name(name in ".{0,20}") {
            let dialect = MySql::default();
            let quoted = dialect.quote_name(&name);
            let tokens = dialect.tokens(&quoted);
            prop_assert_eq!(tokens.len(), 1, "{}", quoted);
            prop_assert!(tokens[0].closed);
            prop_assert!(matches!(tokens[0].kind, TokenKind::Word | TokenKind::QuotedName));
        }
    }
}
