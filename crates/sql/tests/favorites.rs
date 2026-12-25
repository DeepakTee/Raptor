//! Where completion offers the user's own queries, in both dialects.

use raptor_catalog::test_support::{shop_and_billing, snapshot};
use raptor_sql::{
    CompletionItem, CompletionRequest, CompletionTrigger, ItemKind, Language, NamedQuery,
    mysql::MySql, postgres::Postgres,
};

const QUERY: &str = "SELECT *\nFROM orders";
const FAVORITES: &[NamedQuery<'static>] = &[
    NamedQuery { alias: "weekly", name: "Orders of the week", text: QUERY },
    NamedQuery { alias: "sel", name: "Selected", text: "SELECT 2" },
    NamedQuery { alias: "id", name: "Identity", text: "SELECT 3" },
];

/// What is offered at `|`, in both dialects.
fn offered(marked: &str, trigger: CompletionTrigger) -> Vec<CompletionItem> {
    let catalog = snapshot(shop_and_billing());
    let cursor = marked.find('|').unwrap();
    let text = marked.replacen('|', "", 1);
    let request = CompletionRequest {
        text: &text,
        cursor,
        document_version: 1,
        catalog_version: catalog.version(),
        server_version: catalog.settings().version,
        current_schema: Some("shop"),
        recent: &[],
        favorites: FAVORITES,
        trigger,
        cancelled: &|| false,
    };
    let dialects: [&dyn Language; 2] = [&MySql::default(), &Postgres::default()];
    let [mysql, postgres] = dialects.map(|dialect| {
        let list = dialect.complete(&request, &catalog);
        assert_eq!(list.inline, None, "{marked}");
        list.items
    });
    let favorites = |items: &[CompletionItem]| -> Vec<_> {
        items.iter().filter(|item| item.kind == ItemKind::Favorite).cloned().collect()
    };
    assert_eq!(favorites(&mysql), favorites(&postgres), "{marked}");
    mysql
}

fn names(marked: &str) -> Vec<String> {
    let items = offered(marked, CompletionTrigger::Typed);
    let items = items.into_iter().filter(|item| item.kind == ItemKind::Favorite);
    items.map(|item| item.label).collect()
}

#[test]
fn the_alias_offers_the_whole_query_with_its_name() {
    for marked in ["weekly|", "week|", "WEEKLY|", "SELECT 1; weekly|", "-- x\nweekly|\nSELECT 1"] {
        let first = offered(marked, CompletionTrigger::Typed).swap_remove(0);
        assert_eq!((&*first.label, &*first.insert), ("Orders of the week", QUERY), "{marked}");
        assert_eq!(first.detail.as_deref(), Some("weekly"));
        assert_eq!(first.comment.as_deref(), Some(QUERY));
    }
}

#[test]
fn a_missing_delimiter_before_an_empty_line_does_not_matter() {
    for before in ["SELECT * FROM orders", "SELECT * FROM orders o WHERE o.id = 1", "SELECT 1 +"] {
        assert_eq!(names(&format!("{before}\n\nweekly|")), ["Orders of the week"], "{before}");
        assert_eq!(names(&format!("{before}\n  \n  weekly|")), ["Orders of the week"], "{before}");
        assert_eq!(names(&format!("{before}\nweekly|")), [""; 0], "{before}");
    }
}

#[test]
fn nothing_is_offered_inside_a_statement_or_text() {
    for marked in [
        "SELECT weekly|",
        "SELECT * FROM weekly|",
        "SELECT * FROM orders weekly|",
        "SELECT o.weekly|",
        "SELECT '\n\nweekly|'",
        "/*\n\nweekly|",
        "-- weekly|",
    ] {
        assert_eq!(names(marked), [""; 0], "{marked}");
    }
}

#[test]
fn what_fits_the_grammar_comes_first() {
    let labels = |marked| -> Vec<_> {
        let items = offered(marked, CompletionTrigger::Typed);
        items.into_iter().map(|item| item.label).collect()
    };
    let select = labels("se|");
    let place = |label| select.iter().position(|l| l == label).unwrap();
    assert!(place("SELECT") < place("Selected"), "{select:?}");
    assert_eq!(labels("sel|")[0], "Selected", "all of the alias is there");
    let column = labels("SELECT * FROM orders WHERE\n\nid|");
    assert_eq!(column[0], "id");
    assert!(column.contains(&"Identity".into()), "{column:?}");
    // Asked for without a word, all of them are there.
    let all = offered("|", CompletionTrigger::Invoked);
    assert_eq!(all.iter().filter(|item| item.kind == ItemKind::Favorite).count(), 3);
    assert_eq!(names("|"), [""; 0], "but nothing opens by itself");
}
