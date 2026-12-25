//! Prints how long completion takes on the large catalog, over every case in
//! `tests/completion/cases` and some queries chosen to be slow. Run with `--release`.

#[path = "../benches/support/mod.rs"]
mod support;

use std::time::Instant;

use raptor_sql::mysql::MySql;
use support::{LINE, ask, catalog, queries};

fn main() {
    let catalog = catalog();
    let language = MySql::new(catalog.settings());
    let queries = queries();
    // Around the query, a file of 2,000 lines, as in the PRD's targets.
    for (name, before) in [("alone", String::new()), ("in 2,000 lines", LINE.repeat(2_000))] {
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
