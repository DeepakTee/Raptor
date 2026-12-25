use std::fmt;

use raptor_catalog::{CatalogVersion, ServerVersion};
use serde::{Deserialize, Serialize};

use crate::Span;

/// Why completion was asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompletionTrigger {
    /// The user typed. Offers nothing where a popup would be in the way.
    #[default]
    Typed,
    /// The user asked with a shortcut.
    Invoked,
}

/// A query that the user keeps under a name, and the word to type for it.
#[derive(Clone, Copy)]
pub struct NamedQuery<'a> {
    /// The word to type.
    pub alias: &'a str,
    /// What the user calls it.
    pub name: &'a str,
    /// The query.
    pub text: &'a str,
}

/// Everything completion depends on, apart from the catalog (CMP-1).
#[derive(Clone, Copy)]
pub struct CompletionRequest<'a> {
    /// The whole document.
    pub text: &'a str,
    /// The cursor, as a byte offset into `text`.
    pub cursor: usize,
    /// Returned with the result, so a late one can be dropped (CNC-2).
    pub document_version: u64,
    /// The catalog the caller expects to be used.
    pub catalog_version: CatalogVersion,
    /// The connected server's version (CMP-7).
    pub server_version: ServerVersion,
    /// The tab's default schema.
    pub current_schema: Option<&'a str>,
    /// Labels the user accepted before, most recent first.
    pub recent: &'a [String],
    /// The user's favorite queries.
    pub favorites: &'a [NamedQuery<'a>],
    /// Why completion was asked for.
    pub trigger: CompletionTrigger,
    /// Returns true once a newer request has replaced this one (CNC-3).
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
}

impl fmt::Debug for CompletionRequest<'_> {
    /// Leaves out the text, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompletionRequest")
            .field("cursor", &self.cursor)
            .field("document_version", &self.document_version)
            .field("catalog_version", &self.catalog_version)
            .field("trigger", &self.trigger)
            .finish_non_exhaustive()
    }
}

/// What a suggestion is. Decides its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ItemKind {
    /// A column.
    Column,
    /// A column of a primary or foreign key.
    KeyColumn,
    /// A table.
    Table,
    /// A view.
    View,
    /// A common table expression or derived table.
    QueryTable,
    /// A schema.
    Schema,
    /// An alias from the select list.
    Alias,
    /// A built-in function.
    Function,
    /// A stored procedure or function.
    Routine,
    /// A keyword.
    Keyword,
    /// Several words with places to fill in.
    Snippet,
    /// A whole query that the user keeps.
    Favorite,
    /// An allowed value of the column being compared.
    Value,
    /// A complete join condition.
    JoinCondition,
    /// Every column at once.
    AllColumns,
}

/// One suggestion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionItem {
    /// What the popup shows.
    pub label: String,
    /// What replaces the typed word, with quotes and qualifiers where needed.
    pub insert: String,
    /// Where the cursor goes, as a byte offset into `insert`. At its end if none.
    #[serde(default)]
    pub cursor: Option<usize>,
    /// What it is.
    pub kind: ItemKind,
    /// Its type or owning table.
    pub detail: Option<String>,
    /// The comment stored with it, for the side panel. Untrusted text.
    pub comment: Option<String>,
}

/// The answer to a [`CompletionRequest`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionList {
    /// Copied from the request.
    pub document_version: u64,
    /// The version of the catalog that was used.
    pub catalog_version: CatalogVersion,
    /// What accepting an item replaces: the word at the cursor, or nothing.
    pub replace: Span,
    /// Best first. Front ends must not sort them again.
    pub items: Vec<CompletionItem>,
    /// Gray text to show after the cursor when there is one clear continuation.
    pub inline: Option<String>,
}
