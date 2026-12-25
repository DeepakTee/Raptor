//! Prints how long completion takes on the large catalog, over every case in
//! `tests/completion/cases` and some queries chosen to be slow. Run with `--release`.

use std::{fs, path::Path, time::Instant};

use raptor_catalog::{
    CatalogDelta, CatalogSnapshot,
    test_support::{large, shop_and_billing, snapshot},
};
use raptor_sql::{CompletionRequest, CompletionTrigger, Language, mysql::MySql};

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
fn queries() -> Vec<(String, usize, &'static str)> {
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

fn main() {
    let mut delta: CatalogDelta = large();
    delta.changes.extend(shop_and_billing().changes);
    let catalog = snapshot(delta);
    let language = MySql::new(catalog.settings());
    let queries = queries();
    // Around the query, a file of 2,000 lines, as in the PRD's targets.
    let line = "SELECT o.id, c.name FROM shop.orders o JOIN shop.customers c ON c.id = 1;\n";
    for (name, before) in [("alone", String::new()), ("in 2,000 lines", line.repeat(2_000))] {
        let mut times = Vec::new();
        for (query, cursor, schema) in &queries {
            let text = format!("{before}{query}");
            let cursor = before.len() + cursor;
            for _ in 0..20 {
                let started = Instant::now();
                std::hint::black_box(ask(&language, &catalog, &text, cursor, schema));
                times.push((started.elapsed(), query));
            }
        }
        times.sort();
        let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize].0;
        println!(
            "{name}: {} queries, median {:?}, p95 {:?}, p99 {:?}, worst {:?}",
            queries.len(),
            at(0.5),
            at(0.95),
            at(0.99),
            at(1.0)
        );
        let mut shown = Vec::new();
        for (time, text) in times.iter().rev() {
            if !shown.contains(text) && shown.len() < 6 {
                println!("  {time:?}  {text}");
                shown.push(text);
            }
        }
    }
}

fn ask(
    language: &MySql,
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
        trigger: CompletionTrigger::Invoked,
        cancelled: &|| false,
    };
    language.complete(&request, catalog).items.len()
}
