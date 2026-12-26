//! The PostgreSQL dialect, 9.0 and later.

mod classify;
mod functions;
mod keywords;
mod lexer;
mod quote;
mod words;

use raptor_catalog::{CatalogSnapshot, ServerSettings, ServerVersion};

use crate::{
    CompletionList, CompletionRequest, Definition, Diagnostic, Explainable, Language, NoPlan,
    RowSource, Span, StatementFacts, StatementSpan, Token, ValueHint,
    query::{self, Dialect, Function, Grammar, Keywords},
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

    fn explainable(&self, statement: &str) -> Result<Explainable, NoPlan> {
        classify::explainable(statement, self)
    }

    fn complete(
        &self,
        request: &CompletionRequest<'_>,
        catalog: &CatalogSnapshot,
    ) -> CompletionList {
        query::complete(request, catalog, self)
    }

    fn diagnose(
        &self,
        text: &str,
        current_schema: Option<&str>,
        catalog: &CatalogSnapshot,
    ) -> Vec<Diagnostic> {
        query::diagnose(text, current_schema, catalog, self)
    }

    fn define(
        &self,
        text: &str,
        cursor: usize,
        current_schema: Option<&str>,
        catalog: &CatalogSnapshot,
    ) -> Option<Definition> {
        query::define(text, cursor, current_schema, catalog, self)
    }

    fn row_source(&self, statement: &str, table: &str, alias: Option<&str>) -> RowSource {
        query::row_source(statement, table, alias, self)
    }

    fn value_hint(
        &self,
        statement: &str,
        placeholder: Span,
        current_schema: Option<&str>,
        catalog: &CatalogSnapshot,
    ) -> ValueHint {
        query::value_hint(statement, placeholder, current_schema, catalog, self)
    }

    fn unquoted_name(&self, name: &str) -> String {
        self.grammar().fold(name).into_owned()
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

impl Dialect for Postgres {
    fn grammar(&self) -> Grammar {
        Grammar::Postgres
    }

    fn is_name_byte(&self, byte: u8) -> bool {
        lexer::is_name_byte(byte)
    }

    fn quote_always(&self, name: &str) -> String {
        quote::in_quotes(name)
    }

    fn keywords(&self) -> &'static Keywords {
        &keywords::KEYWORDS
    }

    fn functions(&self, catalog: &CatalogSnapshot) -> Vec<Function> {
        functions::all(self.version, catalog)
    }

    /// The usual search path has `public`, and always `pg_catalog`.
    fn implicit_schemas(&self) -> &'static [&'static str] {
        &["public", functions::SCHEMA]
    }

    fn built_in_schema(&self) -> Option<&'static str> {
        Some(functions::SCHEMA)
    }

    fn hidden_columns(&self) -> &'static [&'static str] {
        &["cmax", "cmin", "ctid", "oid", "tableoid", "xmax", "xmin"]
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
