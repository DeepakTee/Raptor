use raptor_catalog::CatalogSnapshot;

use crate::{
    CompletionList, CompletionRequest, Diagnostic, StatementFacts, StatementKind, StatementSpan,
    Token,
};

/// A query language. Every method is a pure function that accepts any text.
///
/// A value is built for one server's settings, because quoting, reserved words
/// and even where a string ends depend on them. Build a new one when they change.
pub trait Language: Send + Sync {
    /// Cuts text into tokens for highlighting. They cover all of it.
    fn tokens(&self, text: &str) -> Vec<Token>;

    /// Finds the statements in a document.
    fn split(&self, text: &str) -> Vec<StatementSpan>;

    /// Works out what running one statement can do.
    fn inspect(&self, statement: &str) -> StatementFacts;

    /// What running one statement can do.
    fn classify(&self, statement: &str) -> StatementKind {
        self.inspect(statement).kind
    }

    /// Suggests what to write at the cursor.
    fn complete(
        &self,
        request: &CompletionRequest<'_>,
        catalog: &CatalogSnapshot,
    ) -> CompletionList;

    /// Finds names that certainly do not exist.
    fn diagnose(
        &self,
        text: &str,
        current_schema: Option<&str>,
        catalog: &CatalogSnapshot,
    ) -> Vec<Diagnostic>;

    /// Adds quotes to a name if it needs them.
    fn quote_name(&self, name: &str) -> String;
}
