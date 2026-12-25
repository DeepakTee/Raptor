//! The queries and catalog that every measurement of completion uses.

use std::{fs, path::Path};

use raptor_catalog::{
    CatalogSnapshot,
    test_support::{large, shop_and_billing, snapshot},
};
use raptor_sql::{CompletionRequest, CompletionTrigger, Language};

/// The large catalog (PRF-3) with the PRD's schemas beside it.
pub fn catalog() -> CatalogSnapshot {
    let mut delta = large();
    delta.changes.extend(shop_and_billing().changes);
    snapshot(delta)
}

/// A line to repeat for a long file.
pub const LINE: &str =
    "SELECT o.id, c.name FROM shop.orders o JOIN shop.customers c ON c.id = 1;\n";

/// On `app_0`, which has 4,000 tables and about 80,000 columns.
const SLOW: &[&str] = &[
    "SELECT |",
    "SELECT c|",
    "SELECT cu|",
    "SELECT cna|",
    "SELECT csx|",
    "SELECT zzz|",
    "SELECT customer_name_3|",
    "SELECT * FROM |",
    "SELECT * FROM c|",
    "SELECT * FROM cust|",
    "SELECT * FROM xqz|",
    "UPDATE |",
    "SELECT * FROM app_0.|",
];

/// Every query in the case files, joined over its lines, with the cursor's place.
pub fn queries() -> Vec<(String, usize, &'static str)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/completion/cases");
    let mut files: Vec<_> = fs::read_dir(folder)
        .expect("the cases exist")
        .map(|e| e.expect("readable").path())
        .collect();
    files.sort();
    let mut texts: Vec<(String, &str)> = SLOW.iter().map(|s| ((*s).to_owned(), "app_0")).collect();
    for file in files {
        let text = fs::read_to_string(file).expect("a case file is text");
        for case in text.split("\ncase:") {
            let lines: Vec<_> = case.lines().filter_map(|l| l.strip_prefix("sql: ")).collect();
            texts.push((lines.join("\n"), "shop"));
        }
    }
    texts
        .into_iter()
        .filter_map(|(text, schema)| {
            let cursor = text.find('|')?;
            Some((text.replace('|', ""), cursor, schema))
        })
        .collect()
}

/// Completes once and returns how many entries there are.
pub fn ask(
    language: &dyn Language,
    catalog: &CatalogSnapshot,
    text: &str,
    cursor: usize,
    schema: &str,
) -> usize {
    let request = CompletionRequest {
        text,
        cursor,
        document_version: 1,
        catalog_version: catalog.version(),
        server_version: catalog.settings().version,
        current_schema: Some(schema),
        recent: &[],
        favorites: &[],
        trigger: CompletionTrigger::Invoked,
        cancelled: &|| false,
    };
    language.complete(&request, catalog).items.len()
}
