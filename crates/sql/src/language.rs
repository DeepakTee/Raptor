use raptor_catalog::CatalogSnapshot;

use crate::{
    CompletionList, CompletionRequest, Definition, Diagnostic, Explainable, Filled, Literal,
    NoPlan, Placeholder, RowSource, Span, StatementFacts, StatementKind, StatementSpan, Token,
    ValueHint, ValueProblem, placeholder,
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

    /// Whether the server can plan one statement without running it, and what the
    /// statement itself does (EXP-4). An `EXPLAIN` in front of it does not count.
    fn explainable(&self, _statement: &str) -> Result<Explainable, NoPlan> {
        Err(NoPlan::NotSupported)
    }

    /// Finds the placeholders of one statement, in order (PAR-1).
    fn placeholders(&self, statement: &str) -> Vec<Placeholder> {
        placeholder::find(statement, self)
    }

    /// Puts a literal in the place of each placeholder. `values` has one for each,
    /// in their order. Fails with the number of the value that does not fit
    /// (PAR-3).
    fn fill(&self, statement: &str, values: &[Literal]) -> Result<Filled, (usize, ValueProblem)> {
        placeholder::fill(statement, values, self)
    }

    /// What is known about the value that a placeholder of a statement waits for.
    fn value_hint(
        &self,
        _statement: &str,
        _placeholder: Span,
        _current_schema: Option<&str>,
        _catalog: &CatalogSnapshot,
    ) -> ValueHint {
        ValueHint::default()
    }

    /// Suggests what to write at the cursor.
    fn complete(
        &self,
        request: &CompletionRequest<'_>,
        catalog: &CatalogSnapshot,
    ) -> CompletionList;

    /// What the name at the cursor stands for (DEF-1). `None` if it is not known, or
    /// if more than one thing fits (DEF-2).
    fn define(
        &self,
        _text: &str,
        _cursor: usize,
        _current_schema: Option<&str>,
        _catalog: &CatalogSnapshot,
    ) -> Option<Definition> {
        None
    }

    /// How much the text confirms of what a server says about a result column
    /// (ORG-3): that it comes from `table`, which the query calls `alias`, if the
    /// server says that too. `Several` is the least to expect without an alias, and
    /// `Unknown` with one.
    fn row_source(&self, _statement: &str, _table: &str, _alias: Option<&str>) -> RowSource {
        RowSource::Unknown
    }

    /// Finds names that certainly do not exist.
    fn diagnose(
        &self,
        text: &str,
        current_schema: Option<&str>,
        catalog: &CatalogSnapshot,
    ) -> Vec<Diagnostic>;

    /// The name that the server reads if this one is written without quotes.
    fn unquoted_name(&self, name: &str) -> String {
        name.into()
    }

    /// Adds quotes to a name if it needs them.
    fn quote_name(&self, name: &str) -> String;

    /// Writes text as a literal.
    fn quote_text(&self, text: &str) -> String;

    /// Writes bytes as a literal.
    fn quote_bytes(&self, bytes: &[u8]) -> String {
        let mut literal = String::with_capacity(bytes.len() * 2 + 3);
        literal.push_str("X'");
        for byte in bytes {
            let _ = std::fmt::Write::write_fmt(&mut literal, format_args!("{byte:02X}"));
        }
        literal.push('\'');
        literal
    }
}
