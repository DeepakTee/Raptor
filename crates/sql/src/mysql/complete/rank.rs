//! The order of suggestions, and the few that are turned into text.

use std::collections::HashSet;

use raptor_catalog::NameMatch;

use crate::CompletionItem;

/// The most entries a list may have.
pub(super) const LIMIT: usize = 200;

/// Something to suggest. Smaller fields come first, in the order written here.
pub(super) struct Candidate<'a> {
    pub matched: NameMatch,
    /// Its row in the PRD's "What it suggests", which lists the best first.
    pub group: u8,
    /// How far away it is: this query, the current schema, other schemas.
    pub distance: u32,
    /// Not linked by a foreign key to a table in the query.
    pub unlinked: bool,
    /// Its place among the names accepted before.
    pub recent: usize,
    /// Its place where it is defined, for what is not alphabetical.
    pub order: (usize, usize),
    /// The name to sort by.
    pub label: &'a str,
    /// It is a name rather than a keyword, so inline text may finish it.
    pub is_name: bool,
    /// Builds the entry. Most candidates never need theirs.
    pub item: Box<dyn Fn() -> CompletionItem + 'a>,
}

/// Sorts candidates and builds the first [`LIMIT`] of them, each once.
pub(super) fn best(candidates: Vec<Candidate<'_>>) -> Vec<CompletionItem> {
    let mut keyed: Vec<_> = candidates.into_iter().map(|c| (c.label.to_lowercase(), c)).collect();
    keyed.sort_by(|(a_name, a), (b_name, b)| {
        let key =
            |c: &Candidate<'_>| (c.matched, c.group, c.distance, c.unlinked, c.recent, c.order);
        key(a).cmp(&key(b)).then_with(|| a_name.cmp(b_name)).then_with(|| a.label.cmp(b.label))
    });
    let mut seen = HashSet::new();
    let items = keyed.iter().map(|(_, candidate)| (candidate.item)());
    items
        .filter(|i| seen.insert((i.label.clone(), i.insert.clone(), i.detail.clone())))
        .take(LIMIT)
        .collect()
}
