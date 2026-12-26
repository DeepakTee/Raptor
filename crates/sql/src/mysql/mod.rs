//! The MySQL dialect, 8.0 and later.

mod classify;
mod functions;
mod keywords;
mod lexer;
mod quote;
mod split;
mod words;

use raptor_catalog::{CatalogSnapshot, ServerSettings, ServerVersion};

use crate::{
    CompletionList, CompletionRequest, Definition, Diagnostic, Explainable, Language, NoPlan,
    RowSource, Span, StatementFacts, StatementSpan, Token, ValueHint,
    query::{self, Dialect, Function, Grammar, Keywords},
};

/// MySQL as one server reads it.
///
/// Build a new value after the server's settings change, and in particular after
/// the session runs `SET sql_mode`: it decides where a string ends.
#[derive(Clone, Debug)]
pub struct MySql {
    /// The newest known version if there is no connection.
    version: ServerVersion,
    /// `"` quotes a name, not a text.
    ansi_quotes: bool,
    /// `\` is an ordinary character in a text.
    plain_backslash: bool,
    /// Built-in functions may have a space before `(`.
    ignore_space: bool,
}

impl MySql {
    /// MySQL as a server with these settings reads it.
    pub fn new(settings: &ServerSettings) -> Self {
        let known = settings.version != ServerVersion::default();
        Self {
            version: if known { settings.version } else { words::NEWEST },
            ansi_quotes: settings.has_mode("ANSI_QUOTES"),
            plain_backslash: settings.has_mode("NO_BACKSLASH_ESCAPES"),
            ignore_space: settings.has_mode("IGNORE_SPACE"),
        }
    }

    /// Describes what fits at the cursor and which names it can see, for
    /// debugging. Shows names from the text, so never log it (SEC-2).
    pub fn describe_scope(
        &self,
        text: &str,
        cursor: usize,
        current_schema: Option<&str>,
        catalog: &CatalogSnapshot,
    ) -> String {
        query::describe(text, cursor, self, current_schema, catalog)
    }
}

impl Default for MySql {
    /// For a tab without a connection.
    fn default() -> Self {
        Self::new(&ServerSettings::default())
    }
}

impl Language for MySql {
    fn tokens(&self, text: &str) -> Vec<Token> {
        lexer::Lexer::new(text, self).collect()
    }

    fn split(&self, text: &str) -> Vec<StatementSpan> {
        split::split(text, self)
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

    fn quote_name(&self, name: &str) -> String {
        quote::quote_name(name, self)
    }

    fn quote_text(&self, text: &str) -> String {
        quote::quote_text(text, self)
    }
}

impl Dialect for MySql {
    fn grammar(&self) -> Grammar {
        Grammar::MySql
    }

    fn is_name_byte(&self, byte: u8) -> bool {
        lexer::is_name_byte(byte)
    }

    fn quote_always(&self, name: &str) -> String {
        quote::in_backticks(name)
    }

    fn keywords(&self) -> &'static Keywords {
        &keywords::KEYWORDS
    }

    fn functions(&self, _: &CatalogSnapshot) -> Vec<Function> {
        functions::all(self.version).collect()
    }
}
