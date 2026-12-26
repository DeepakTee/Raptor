//! Parses queries, resolves their names and suggests what to write. Shared by
//! the dialects, which say through [`Dialect`] how they differ.

mod complete;
mod define;
mod diagnose;
mod parser;
mod rows;
mod scope;

use std::borrow::Cow;

use raptor_catalog::CatalogSnapshot;

pub(crate) use complete::{complete, keywords::Keywords, value_hint};
pub(crate) use define::define;
pub(crate) use diagnose::diagnose;
pub(crate) use rows::row_source;
pub(crate) use scope::describe;

use crate::Language;

/// Which statements exist and how they are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Grammar {
    #[default]
    MySql,
    Postgres,
}

/// A built-in function.
#[derive(Clone, Copy)]
pub(crate) struct Function {
    pub name: &'static str,
    /// Empty if it takes none.
    pub arguments: &'static str,
    pub about: &'static str,
    /// Worth showing before anything is typed.
    pub common: bool,
}

/// What the shared code asks about a language.
pub(crate) trait Dialect: Language {
    fn grammar(&self) -> Grammar;

    /// Whether a byte can go on with a name without quotes.
    fn is_name_byte(&self, byte: u8) -> bool;

    /// Puts a name in quotes whether or not it needs them.
    fn quote_always(&self, name: &str) -> String;

    fn keywords(&self) -> &'static Keywords;

    /// Built-in functions that the server has.
    fn functions(&self, catalog: &CatalogSnapshot) -> Vec<Function>;

    /// Schemas whose names need no qualifier besides the current one's.
    fn implicit_schemas(&self) -> &'static [&'static str] {
        &[]
    }

    /// The schema that holds the functions in [`Self::functions`].
    fn built_in_schema(&self) -> Option<&'static str> {
        None
    }

    /// Columns that every table has and that no catalog lists.
    fn hidden_columns(&self) -> &'static [&'static str] {
        &[]
    }
}

impl Grammar {
    /// A name written without quotes, as the server reads it.
    pub(crate) fn fold(self, name: &str) -> Cow<'_, str> {
        if self == Self::Postgres && name.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(name.to_ascii_lowercase())
        } else {
            Cow::Borrowed(name)
        }
    }
}
