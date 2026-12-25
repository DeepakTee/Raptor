//! Work for `scripts/instructions.sh`, which counts only what runs inside
//! `measured_work`. The argument chooses what to measure.

#[path = "../benches/support/mod.rs"]
mod support;

use std::hint::black_box;

use raptor_catalog::CatalogSnapshot;
use raptor_sql::{Language, mysql::MySql};
use support::{LINE, ask, catalog, queries};

type Queries = [(String, usize, &'static str)];

#[inline(never)]
fn measured_work(
    what: &str,
    language: &MySql,
    catalog: &CatalogSnapshot,
    queries: &Queries,
    file: &str,
) {
    match what {
        "completion" => {
            for (text, cursor, schema) in queries {
                black_box(ask(language, catalog, text, *cursor, schema));
            }
        }
        "split" => {
            black_box(language.split(file));
        }
        other => panic!("there is nothing called `{other}` to measure"),
    }
}

fn main() {
    let what = std::env::args().nth(1).expect("say what to measure");
    let catalog = catalog();
    let language = MySql::new(catalog.settings());
    // Proves that the check notices a slowdown: see docs/reports/M1-performance.md.
    let repeats = if std::env::var_os("ARTIFICIAL_SLOWDOWN").is_some() { 2 } else { 1 };
    let queries = queries();
    let queries: Vec<_> = (0..repeats).flat_map(|_| queries.clone()).collect();
    measured_work(&what, &language, &catalog, &queries, &LINE.repeat(2_000 * repeats));
}
