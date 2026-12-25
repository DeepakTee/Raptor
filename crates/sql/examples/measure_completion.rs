//! Prints how long completion takes on the large catalog, over every case in
//! `tests/completion/cases` and some queries chosen to be slow. Run with `--release`,
//! and with `postgres` at the end for that dialect.

#[path = "../benches/support/mod.rs"]
mod support;

use std::time::Instant;

use raptor_catalog::{
    CatalogDelta, CatalogSnapshot, ObjectDef, ObjectKind, SchemaChange, SchemaDef, SchemaNames,
};
use raptor_sql::{Language, mysql::MySql, postgres::Postgres};
use support::{LINE, ask, catalog, queries};

/// A PostgreSQL server lists its own functions, about 3,000 of them.
fn server_functions(catalog: &CatalogSnapshot) -> CatalogDelta {
    let function = |ix: u32| ObjectDef {
        variant: format!("{ix}"),
        returns: Some("text".into()),
        ..ObjectDef::new(ObjectKind::Function, format!("function_{ix}"))
    };
    let objects: Vec<_> = (0..3_000).map(function).collect();
    let names = |name: &str, objects| SchemaNames { name: name.into(), objects };
    let mut schemas: Vec<_> = catalog
        .schemas()
        .map(|s| names(s.name(), s.def().objects.iter().map(|o| o.object_name()).collect()))
        .collect();
    schemas.push(names("pg_catalog", objects.iter().map(|o| o.object_name()).collect()));
    let functions = SchemaDef { name: "pg_catalog".into(), objects, ..SchemaDef::default() };
    let changes = vec![SchemaChange::Names(schemas), SchemaChange::Structure(functions)];
    CatalogDelta { settings: None, changes }
}

fn main() {
    let mut catalog = catalog();
    let dialect = std::env::args().nth(1).unwrap_or_default();
    if dialect == "postgres" {
        catalog = catalog.apply(server_functions(&catalog));
    }
    let language: Box<dyn Language> = match &*dialect {
        "postgres" => Box::new(Postgres::default()),
        _ => Box::new(MySql::new(catalog.settings())),
    };
    let queries = queries();
    // Around the query, a file of 2,000 lines, as in the PRD's targets.
    for (name, before) in [("alone", String::new()), ("in 2,000 lines", LINE.repeat(2_000))] {
        let mut times = Vec::new();
        for (query, cursor, schema) in &queries {
            let text = format!("{before}{query}");
            let cursor = before.len() + cursor;
            for _ in 0..20 {
                let started = Instant::now();
                std::hint::black_box(ask(&*language, &catalog, &text, cursor, schema));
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
