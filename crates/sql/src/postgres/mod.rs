//! The PostgreSQL dialect, 9.0 and later.

mod classify;
mod lexer;
mod quote;
mod words;

use raptor_catalog::{CatalogSnapshot, ServerSettings, ServerVersion};

use crate::{
    CompletionList, CompletionRequest, Diagnostic, Language, StatementFacts, StatementSpan, Token,
    split::split_tokens,
};

/// PostgreSQL as one server reads it.
///
/// Build a new value after the server's settings change: they decide where a
/// string ends.
#[derive(Clone, Debug)]
pub struct Postgres {
    /// The newest known version if there is no connection.
    version: ServerVersion,
    /// `\` starts an escape in every text, as it did by default before 9.1.
    backslash_escapes: bool,
}

impl Postgres {
    /// PostgreSQL as a server with these settings reads it.
    pub fn new(settings: &ServerSettings) -> Self {
        let known = settings.version != ServerVersion::default();
        Self {
            version: if known { settings.version } else { words::NEWEST },
            backslash_escapes: settings.has_mode("BACKSLASH_ESCAPES"),
        }
    }
}

impl Default for Postgres {
    /// For a tab without a connection.
    fn default() -> Self {
        Self::new(&ServerSettings::default())
    }
}

impl Language for Postgres {
    fn tokens(&self, text: &str) -> Vec<Token> {
        lexer::Lexer::new(text, self).collect()
    }

    fn split(&self, text: &str) -> Vec<StatementSpan> {
        split_tokens(text.len(), lexer::Lexer::new(text, self))
    }

    fn inspect(&self, statement: &str) -> StatementFacts {
        classify::inspect(statement, self)
    }

    fn complete(&self, _: &CompletionRequest<'_>, _: &CatalogSnapshot) -> CompletionList {
        CompletionList::default()
    }

    fn diagnose(&self, _: &str, _: Option<&str>, _: &CatalogSnapshot) -> Vec<Diagnostic> {
        Vec::new()
    }

    fn quote_name(&self, name: &str) -> String {
        quote::quote_name(name)
    }

    fn quote_text(&self, text: &str) -> String {
        quote::quote_text(text)
    }

    fn quote_bytes(&self, bytes: &[u8]) -> String {
        quote::quote_bytes(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_end_where_psql_ends_them() {
        let body = "CREATE OR REPLACE FUNCTION f() RETURNS int BEGIN ATOMIC \
                    SELECT CASE WHEN true THEN 1 END; SELECT 2; END";
        let rule = "CREATE RULE r AS ON INSERT TO t DO (SELECT 1; SELECT 2)";
        let quoted = "CREATE FUNCTION f() RETURNS int AS $$ BEGIN; END; $$ LANGUAGE plpgsql";
        for (text, expected) in [
            (
                "SELECT 1; SELECT ';', \"a;b\", $$;$$ -- ;\n; SELECT 3",
                &["SELECT 1", "SELECT ';', \"a;b\", $$;$$", "SELECT 3"][..],
            ),
            ("BEGIN; SELECT 1; END; SELECT 2", &["BEGIN", "SELECT 1", "END", "SELECT 2"]),
            ("SELECT ((1; SELECT 2", &["SELECT ((1", "SELECT 2"]),
            (";; -- nothing\n", &[]),
            (&format!("{body}; SELECT 3"), &[body, "SELECT 3"]),
            (&format!("{rule}; SELECT 3"), &[rule, "SELECT 3"]),
            (&format!("{quoted}; SELECT 3"), &[quoted, "SELECT 3"]),
        ] {
            let found = Postgres::default().split(text);
            let found: Vec<_> = found.iter().map(|s| &text[s.text.range()]).collect();
            assert_eq!(found, expected, "{text}");
        }
    }
}
