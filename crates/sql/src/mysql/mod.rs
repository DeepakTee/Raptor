//! The MySQL dialect, 8.0 and later.

mod classify;
mod complete; // M1-7
mod lexer;
mod parser;
mod quote;
mod scope;
mod split;
mod words;

use raptor_catalog::{CatalogSnapshot, ServerSettings, ServerVersion};

use crate::{
    CompletionList, CompletionRequest, Diagnostic, Language, StatementFacts, StatementSpan, Token,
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
        scope::describe(text, cursor, self, current_schema, catalog)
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

    /// Offers nothing until M1-7.
    fn complete(
        &self,
        request: &CompletionRequest<'_>,
        catalog: &CatalogSnapshot,
    ) -> CompletionList {
        CompletionList {
            document_version: request.document_version,
            catalog_version: catalog.version(),
            ..CompletionList::default()
        }
    }

    /// Finds nothing until M1-7.
    fn diagnose(&self, _: &str, _: Option<&str>, _: &CatalogSnapshot) -> Vec<Diagnostic> {
        Vec::new()
    }

    fn quote_name(&self, name: &str) -> String {
        quote::quote_name(name, self)
    }
}
