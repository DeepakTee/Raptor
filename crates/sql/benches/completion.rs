//! Timings with `criterion`: `cargo bench -p raptor-sql`.

mod support;

use std::{hint::black_box, time::Duration};

use criterion::{Criterion, criterion_group, criterion_main};
use raptor_sql::{Language, mysql::MySql};
use support::{LINE, ask, catalog, queries};

fn completion(c: &mut Criterion) {
    let catalog = catalog();
    let language = MySql::new(catalog.settings());
    let queries = queries();
    c.bench_function("complete, every case", |b| {
        b.iter(|| {
            for (text, cursor, schema) in &queries {
                black_box(ask(&language, &catalog, text, *cursor, schema));
            }
        });
    });
    for text in ["SELECT ", "SELECT customer_name_3", "SELECT * FROM cust"] {
        c.bench_function(&format!("complete, {text}"), |b| {
            b.iter(|| ask(&language, &catalog, black_box(text), text.len(), "app_0"));
        });
    }
    let file = LINE.repeat(2_000);
    c.bench_function("complete, in 2,000 lines", |b| {
        b.iter(|| ask(&language, &catalog, black_box(&file), 9, "shop"));
    });
    c.bench_function("split, 2,000 lines", |b| b.iter(|| language.split(black_box(&file))));
    c.bench_function("diagnose, 2,000 lines", |b| {
        b.iter(|| language.diagnose(black_box(&file), Some("shop"), &catalog));
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(20)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2));
    targets = completion
}
criterion_main!(benches);
