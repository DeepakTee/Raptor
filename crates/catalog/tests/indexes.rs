//! Compares every index with a simple search through everything.

use std::collections::BTreeSet;

use proptest::prelude::*;
use raptor_catalog::{
    test_support::{LARGE_COLUMNS, LARGE_TABLES, large, snapshot, table},
    *,
};

/// Few letters, so that names collide, share prefixes and differ only in case.
fn name() -> impl Strategy<Value = String> {
    "[abAB_1é]{1,8}"
}

fn schema() -> impl Strategy<Value = Vec<(String, Vec<String>)>> {
    prop::collection::vec((name(), prop::collection::vec(name(), 0..6)), 0..12)
}

fn build(tables: &[(String, Vec<String>)], name_case: NameCase) -> CatalogSnapshot {
    let objects = tables
        .iter()
        .map(|(name, columns)| {
            let columns: Vec<_> = columns.iter().map(|c| (c.as_str(), "int")).collect();
            table(name, &columns)
        })
        .collect();
    let schema = SchemaDef { name: "s".into(), objects, ..SchemaDef::default() };
    snapshot(CatalogDelta {
        settings: Some(ServerSettings { name_case, ..ServerSettings::default() }),
        changes: vec![SchemaChange::Structure(schema)],
    })
}

fn at_least(typed: &str, name: &str, worst: NameMatch) -> bool {
    match_name(typed, name).is_some_and(|m| m <= worst)
}

/// Whether the words of `name`, cut the plain way, can spell `typed`.
fn spells(typed: &[char], words: &[Vec<char>]) -> bool {
    let Some((word, rest)) = words.split_first() else { return typed.is_empty() };
    typed.is_empty()
        || (0..=word.len().min(typed.len()))
            .any(|n| word[..n] == typed[..n] && spells(&typed[n..], rest))
}

fn words(name: &str) -> Vec<Vec<char>> {
    let mut words = Vec::<Vec<char>>::new();
    let mut previous = '_';
    for c in name.chars() {
        if c.is_alphanumeric() {
            let joins = previous.is_alphanumeric()
                && !(c.is_uppercase() && !previous.is_uppercase())
                && c.is_numeric() == previous.is_numeric();
            if !joins {
                words.push(vec![]);
            }
            words.last_mut().unwrap().extend(c.to_lowercase());
        }
        previous = c;
    }
    words
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn object_lookups_agree_with_a_linear_search(
        tables in schema(), typed in name(), sensitive in any::<bool>(),
    ) {
        let case = if sensitive { NameCase::Sensitive } else { NameCase::ComparedLower };
        let catalog = build(&tables, case);
        let schema = catalog.schema("s").unwrap();
        let same = |name: &str| {
            name == typed || (!sensitive && name.to_lowercase() == typed.to_lowercase())
        };
        let expected = schema.objects().any(|o| same(o.name()));
        let found = schema.relation(&typed);
        prop_assert_eq!(found.is_some(), expected);
        prop_assert!(found.is_none_or(|o| same(o.name())));

        let ids = |found: Vec<ObjectView<'_>>| {
            let count = found.len();
            let ids: BTreeSet<_> = found.into_iter().map(ObjectView::id).collect();
            assert_eq!(ids.len(), count, "nothing is returned twice");
            ids
        };
        let linear = |matches: &dyn Fn(&str) -> bool| {
            schema.objects().filter(|o| matches(o.name())).map(ObjectView::id).collect::<BTreeSet<_>>()
        };
        prop_assert_eq!(
            ids(schema.objects_with_prefix(&typed).collect()),
            linear(&|n| at_least(&typed, n, NameMatch::Prefix))
        );
        let letters: Vec<_> =
            typed.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
        prop_assert_eq!(
            ids(schema.objects_with_word_start(&typed).collect()),
            linear(&|n| !letters.is_empty() && spells(&letters, &words(n)))
        );
    }

    #[test]
    fn column_lookups_agree_with_a_linear_search(tables in schema(), typed in name()) {
        let catalog = build(&tables, NameCase::Sensitive);
        let schema = catalog.schema("s").unwrap();
        let all = || schema.objects().flat_map(ObjectView::columns);
        let linear = |matches: &dyn Fn(&str) -> bool| {
            all().filter(|c| matches(c.name())).map(ColumnView::id).collect::<BTreeSet<_>>()
        };
        let folded = typed.to_lowercase();
        prop_assert_eq!(
            schema.columns_named(&typed).map(ColumnView::id).collect::<BTreeSet<_>>(),
            linear(&|n| n.to_lowercase() == folded)
        );
        prop_assert_eq!(
            schema.columns_with_prefix(&typed).map(ColumnView::id).collect::<BTreeSet<_>>(),
            linear(&|n| n.to_lowercase().starts_with(&folded))
        );
        let letters: Vec<_> = folded.chars().filter(|c| c.is_alphanumeric()).collect();
        prop_assert_eq!(
            schema.columns_with_word_start(&typed).map(ColumnView::id).collect::<BTreeSet<_>>(),
            linear(&|n| !letters.is_empty() && spells(&letters, &words(n)))
        );
        for object in schema.objects() {
            let expected = object.columns().find(|c| c.name().to_lowercase() == folded);
            prop_assert_eq!(
                object.column(&typed).map(|c| c.name().to_lowercase()),
                expected.map(|c| c.name().to_lowercase())
            );
        }
    }

    #[test]
    fn matching_never_panics(typed in ".{0,12}", name in ".{0,24}") {
        let _ = match_name(&typed, &name);
        let catalog = build(&[(name.clone(), vec![name])], NameCase::Sensitive);
        let schema = catalog.schema("s").unwrap();
        let _ = schema.objects_with_word_start(&typed).count();
        let _ = schema.columns_with_prefix(&typed).count();
    }
}

#[test]
fn reverse_keys_agree_with_a_linear_search_on_the_large_catalog() {
    let catalog = snapshot(large());
    let tables = || catalog.schemas().flat_map(SchemaView::objects);
    assert_eq!(tables().count(), LARGE_TABLES);
    assert_eq!(tables().map(|t| t.columns().len()).sum::<usize>(), LARGE_COLUMNS);
    let mut expected = std::collections::BTreeMap::<ObjectId, usize>::new();
    for key in tables().flat_map(ObjectView::foreign_keys) {
        *expected.entry(key.target().unwrap().id()).or_default() += 1;
    }
    for table in tables() {
        let count = expected.get(&table.id()).copied().unwrap_or_default();
        assert_eq!(table.referenced_by().count(), count, "{}", table.name());
    }
    assert_eq!(large(), large(), "the generator is repeatable");
}
