//! Prints how long lexing, splitting, classifying and resolving names take. Run with `--release`.

use std::{hint::black_box, time::Instant};

use raptor_catalog::test_support::{shop_and_billing, snapshot};
use raptor_sql::{Language, mysql::MySql};

const STATEMENT: &str = "SELECT o.id, c.name, SUM(i.qty) AS total -- lines
FROM shop.orders o
JOIN customers c ON c.id = o.customer_id
JOIN order_items i ON i.order_id = o.id
WHERE o.status IN ('new', 'paid') AND o.created_at > '2026-01-01'
GROUP BY o.id, c.name ORDER BY total DESC LIMIT 100;

";

fn main() {
    let language = MySql::default();
    let catalog = snapshot(shop_and_billing());
    for (name, size) in [("one statement", 1), ("10 KB", 10_000), ("1 MB", 1_000_000)] {
        let text = STATEMENT.repeat(size / STATEMENT.len() + 1);
        time(&format!("tokens, {name}"), || language.tokens(black_box(&text)).len());
        time(&format!("split, {name}"), || language.split(black_box(&text)).len());
        // As one statement: a huge INSERT is the usual large one.
        let insert =
            format!("INSERT INTO t VALUES {}", "(1, 'text', NOW()),".repeat(size / 19 + 1));
        // The cursor is in the last statement, after the select list's `o.`.
        let cursor = text.rfind("o.id, c.name, SUM").unwrap_or_default() + 2;
        let scope = || language.describe_scope(black_box(&text), cursor, Some("shop"), &catalog);
        assert!(scope().contains("of: o = o = shop.orders"));
        time(&format!("scope, {name}"), || scope().len());
        // Under the limit past which nothing is parsed.
        let count = (size / (STATEMENT.len() + 10)).clamp(1, 3_800);
        let long = STATEMENT.repeat(count).replace(';', " UNION ALL ") + "SELECT o. FROM orders o";
        assert!(long.len() < 1_000_000);
        let scope =
            || language.describe_scope(black_box(&long), long.len() - 14, Some("shop"), &catalog);
        assert!(scope().contains("of: o = o = orders"));
        time(&format!("scope in one long query, {name}"), || scope().len());
        time(&format!("inspect, {name}"), || language.inspect(black_box(&insert)).kind as usize);
    }
}

fn time(what: &str, mut work: impl FnMut() -> usize) {
    let mut times: Vec<_> = (0..200)
        .map(|_| {
            let started = Instant::now();
            black_box(work());
            started.elapsed()
        })
        .collect();
    times.sort();
    let us = |at: usize| times[at].as_secs_f64() * 1e6;
    println!("{what}: median {:.1} us, p95 {:.1} us", us(100), us(190));
}
