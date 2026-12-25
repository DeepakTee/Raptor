use std::{fmt::Write, fs, sync::LazyLock, time::Instant};

use proptest::prelude::*;
use raptor_catalog::test_support::{shop_and_billing, snapshot};

use super::*;
use crate::{
    Language, TokenKind,
    mysql::MySql,
    query::parser::{Clause, Query},
};

/// Every construct the parser knows. Each is complete and correct.
const CONSTRUCTS: &[&str] = &[
    // Joins
    "SELECT c.id, o.total amt FROM customers c JOIN orders AS o ON o.customer_id = c.id",
    "SELECT * FROM orders o LEFT OUTER JOIN customers USING (id), products p",
    "SELECT * FROM customers c JOIN (orders o JOIN order_items i ON i.order_id = o.id) ON 1",
    "SELECT * FROM orders NATURAL JOIN billing.invoices",
    "SELECT id FROM orders PARTITION (p0) AS o USE INDEX FOR JOIN (by_name) WHERE o.id = 1",
    // Clauses
    "SELECT DISTINCT status s, COUNT(*) AS n FROM orders WHERE total > 5 AND NOT status = 'new' \
     GROUP BY s WITH ROLLUP HAVING n > 1 ORDER BY n DESC, s LIMIT 5 OFFSET 2",
    "SELECT id FROM orders WHERE status IN ('new', 'paid') AND total BETWEEN 1 AND 2 FOR UPDATE",
    "SELECT RANK() OVER w, SUM(total) OVER (PARTITION BY status ORDER BY id) FROM orders \
     WINDOW w AS (ORDER BY total)",
    // CTEs
    "WITH t (a, b) AS (SELECT id, name FROM customers), u AS (SELECT a FROM t) SELECT * FROM u",
    "WITH RECURSIVE n AS (SELECT 1 AS i UNION ALL SELECT i + 1 FROM n) SELECT i FROM n",
    // Derived tables
    "SELECT x.a FROM (SELECT total, status FROM orders) AS x (a, b)",
    "SELECT * FROM customers c, LATERAL (SELECT total FROM orders o WHERE o.id = c.id) x",
    "SELECT j.a FROM JSON_TABLE('[1]', '$[*]' COLUMNS (a INT PATH '$')) j",
    // Unions
    "SELECT id AS a FROM customers UNION ALL SELECT total FROM orders ORDER BY a LIMIT 1",
    "(SELECT id FROM customers) UNION (SELECT id FROM orders) ORDER BY id",
    "TABLE customers",
    "VALUES ROW(1, 2), ROW(3, 4)",
    // Subqueries
    "SELECT (SELECT MAX(o.total) FROM orders o WHERE o.customer_id = c.id) FROM customers c",
    "SELECT * FROM customers c WHERE EXISTS (SELECT 1 FROM orders o WHERE o.id = c.id) AND id = 1",
    // Expressions
    "SELECT CASE status WHEN 'new' THEN 1 ELSE total END, CAST(total AS CHAR), \
     EXTRACT(YEAR FROM created_at), created_at + INTERVAL 1 DAY FROM orders",
    // Changes
    "INSERT INTO customers (id, name) VALUES (1, 'a') AS fresh ON DUPLICATE KEY UPDATE \
     name = fresh.name",
    "INSERT INTO customers (id) SELECT o.id FROM orders o ON DUPLICATE KEY UPDATE id = o.id",
    "REPLACE customers SET id = 1, name = 'a'",
    "UPDATE orders o JOIN customers c ON o.customer_id = c.id SET o.status = 'new', total = 0 \
     WHERE c.id = 1 ORDER BY total LIMIT 1",
    "DELETE FROM orders WHERE id = 1 LIMIT 1",
    "DELETE o, c.* FROM orders o JOIN customers c ON 1 WHERE c.id = 1",
    "DELETE FROM o USING orders o JOIN customers c ON 1 WHERE c.id = 1",
    "WITH t AS (SELECT 1 AS a) UPDATE orders SET total = 0 WHERE id IN (SELECT a FROM t)",
    // Others
    "EXPLAIN ANALYZE SELECT id FROM orders",
    "CREATE TABLE copy AS SELECT id FROM orders",
    "CALL shop.refresh(1)",
    "TRUNCATE TABLE orders",
    "USE shop",
];

fn catalog() -> &'static CatalogSnapshot {
    static CATALOG: LazyLock<CatalogSnapshot> = LazyLock::new(|| snapshot(shop_and_billing()));
    &CATALOG
}

/// The scope at `|`, or at the end.
fn at(sql: &str) -> String {
    let cursor = sql.find('|').unwrap_or(sql.len());
    describe(&sql.replacen('|', "", 1), cursor, &MySql::default(), Some("shop"), catalog())
}

/// The value of a line of a description.
fn line<'a>(description: &'a str, label: &str) -> Option<&'a str> {
    description.lines().find_map(|l| l.strip_prefix(label)?.strip_prefix(": "))
}

fn check(sql: &str, expected: &[(&str, &str)]) {
    let found = at(sql);
    for (label, value) in expected {
        assert_eq!(line(&found, label), Some(*value), "{label} in `{sql}`:\n{found}");
    }
}

/// Parses all of a text as one statement without a cursor.
fn whole(text: &str) -> Input {
    let dialect = MySql::default();
    Input {
        tokens: dialect.tokens(text).into_iter().filter(|t| !t.is_trivia()).collect(),
        ..Input::default()
    }
}

/// Places between tokens, from the start to the end.
fn boundaries(sql: &str) -> Vec<usize> {
    let tokens = MySql::default().tokens(sql).into_iter().filter(|t| !t.is_trivia()).count();
    let mut found = Vec::with_capacity(tokens + 1);
    for token in MySql::default().tokens(sql) {
        if token.kind == TokenKind::Whitespace {
            found.push(token.span.end);
        } else {
            found.push(token.span.start);
        }
    }
    found.push(sql.len());
    found.dedup();
    found
}

#[test]
fn every_construct_is_understood_whole() {
    for sql in CONSTRUCTS {
        let input = whole(sql);
        let tree = parser::parse(sql, &input);
        assert_eq!(tree.gaps, 0, "{sql}\n{tree:#?}");
    }
}

/// `tests/data/scope.txt` holds what the parser says for every construct, cut
/// off at every token. Read the differences before accepting a change:
/// `UPDATE_SCOPE=1 cargo test -p raptor-sql cut_off`.
#[test]
fn every_construct_is_understood_cut_off_at_every_token() {
    let mut found = String::from(
        "# Written by the test `every_construct_is_understood_cut_off_at_every_token`.\n",
    );
    for sql in CONSTRUCTS {
        let _ = writeln!(found, "\n{sql}");
        for end in boundaries(sql) {
            let cut = &sql[..end];
            let scope = at(cut);
            assert_eq!(line(&scope, "gaps"), None, "{cut}\n{scope}");
            let shown = cut.char_indices().rev().nth(17).map_or(cut, |(at, _)| &cut[at..]);
            let _ = writeln!(found, "{shown:>18}| {}", scope.trim_end().replace('\n', " · "));
        }
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/scope.txt");
    if std::env::var_os("UPDATE_SCOPE").is_some() {
        fs::write(path, &found).expect("the file can be written");
    }
    let expected = fs::read_to_string(path).unwrap_or_default();
    for (found, expected) in found.lines().zip(expected.lines()) {
        assert_eq!(found, expected);
    }
    assert_eq!(found.lines().count(), expected.lines().count());
}

#[test]
fn the_cursor_does_not_hide_tables_behind_it() {
    let catalog = catalog();
    let dialect = MySql::default();
    let tables = |scope: &Scope<'_>| -> Vec<usize> {
        scope.tree.blocks.iter().map(|b| b.sources.len()).collect()
    };
    for sql in CONSTRUCTS {
        let input = whole(sql);
        let complete = analyze(sql, &input, Some("shop"), catalog, &dialect, &|| false).unwrap();
        for cursor in boundaries(sql) {
            let Some(input) = parser::at_cursor(sql, cursor, &dialect) else { continue };
            let scope = analyze(sql, &input, Some("shop"), catalog, &dialect, &|| false).unwrap();
            if matches!(scope.position(), Position::Value { .. } | Position::AfterValue(_)) {
                let (before, after) = sql.split_at(cursor);
                assert_eq!(tables(&scope), tables(&complete), "{before}|{after}\n{scope}");
            }
        }
    }
}

#[test]
fn joins_that_merge_columns() {
    let star = |sql: &str, expected| check(sql, &[("stands for", expected)]);
    star(
        "SELECT *| FROM order_items i JOIN billing.invoices v USING (order_id)",
        "(order_id, id, product_id, qty, id, amount)",
    );
    star(
        "SELECT *| FROM order_items NATURAL JOIN billing.invoices",
        "(id, order_id, product_id, qty, amount)",
    );
    star(
        "SELECT *| FROM products, customers c JOIN `group` g USING (id, name)",
        "(id, sku, name, id, name, email)",
    );
    star(
        "SELECT *| FROM products JOIN (customers c JOIN `group` g USING (name)) USING (id)",
        "(id, sku, name, name, email)",
    );
}

#[test]
fn a_comma_binds_less_than_a_join() {
    check(
        "SELECT * FROM products p, customers c JOIN orders o ON |",
        &[(
            "sees",
            "c = customers (id, name, email), \
             o = orders (id, customer_id, status, total, created_at) [select]",
        )],
    );
}

#[test]
fn unfinished_text_around_the_cursor() {
    let customers = "c = customers (id, name, email)";
    for sql in [
        "SELECT EXTRACT(YEAR FROM c.| FROM customers c",
        "SELECT TRIM(c.| FROM customers c",
        "SELECT CAST(c.| FROM customers c",
        "SELECT IF(c.id, (c.| FROM customers c",
        "SELECT a b c d, c.| FROM customers c",
        "SELECT + = c.| FROM customers c",
        "SELECT * FROM customers c WHERE c.id = AND c.|",
        "SELECT * FROM customers c JOIN WHERE c.|",
        "SELECT * FROM customers c GROUP c.|",
        "SELECT * FROM customers c WHERE ) c.|",
        "SELECT `c`.`na| FROM customers c",
        "SELECT id FROM orders SELECT c.| FROM customers c",
        "CREATE PROCEDURE p() BEGIN DECLARE x INT; IF x THEN SELECT c.| FROM customers c; END IF; END",
        "CREATE VIEW v AS SELECT c.| FROM customers c",
        "/*!80000 SELECT c.| FROM customers c */",
    ] {
        let found = at(sql);
        let of = line(&found, "of").unwrap_or_default();
        assert!(of.ends_with(customers), "{sql}\n{found}");
    }
}

#[test]
fn names_in_expressions_are_only_columns() {
    let names = |sql: &str| -> String {
        let input = whole(sql);
        let tree = parser::parse(sql, &input);
        let names = tree.names.iter().map(|n| {
            assert_ne!(n.clause, Clause::Other);
            assert!(n.env.view.is_some());
            n.names.iter().map(|p| &*p.text).collect::<Vec<_>>().join(".")
        });
        names.collect::<Vec<_>>().join(" ")
    };
    for (sql, expected) in [
        ("SELECT a, t.b AS x, s.t.c y FROM t", "a t.b s.t.c"),
        ("SELECT EXTRACT(YEAR FROM a), DATE_ADD(b, INTERVAL 1 DAY) FROM t", "a b"),
        ("SELECT CAST(a AS SIGNED), CONVERT(b USING utf8mb4), CONVERT(c, CHAR) FROM t", "a b c"),
        (
            "SELECT TIMESTAMPDIFF(DAY, a, b), TRIM(BOTH 'x' FROM c), SUBSTRING(d FROM 1 FOR 2) FROM t",
            "a b c d",
        ),
        ("SELECT MATCH (a) AGAINST ('x' IN NATURAL LANGUAGE MODE), b FROM t", "a b"),
        ("SELECT MATCH (a) AGAINST ('x' IN BOOLEAN MODE), b FROM t", "a b"),
        ("SELECT GROUP_CONCAT(DISTINCT a ORDER BY b DESC SEPARATOR ', ') FROM t", "a b"),
        ("SELECT JSON_VALUE(a, '$' RETURNING DATE NULL ON EMPTY), b->>'$.x' FROM t", "a b"),
        (
            "SELECT a COLLATE utf8mb4_bin, _utf8mb4'x', N'x', DATE '2026-01-01', {d '2026-01-01'} FROM t",
            "a",
        ),
        (
            "SELECT SUM(a) OVER w, SUM(b) OVER (w ROWS UNBOUNDED PRECEDING) FROM t WINDOW w AS (ORDER BY c)",
            "a b c",
        ),
        ("SELECT a FROM t WHERE b LIKE 'x' ESCAPE '|' AND 1 MEMBER OF (c)", "a b c"),
        ("SELECT my_function(a), s.f(b), @x, @@sql_mode, TRUE FROM t", "a b"),
    ] {
        assert_eq!(names(sql), expected, "{sql}");
    }
}

#[test]
fn deep_nesting_neither_overflows_nor_hangs() {
    let started = Instant::now();
    for (open, close) in [("(", ")"), ("(SELECT * FROM ", ") x"), ("f(", ")"), ("(SELECT ", "")] {
        for depth in [10_000, 100_000] {
            let sql = format!("SELECT {}c.", open.repeat(depth));
            assert_eq!(line(&at(&sql), "at"), Some("too large"), "{open}");
            let sql = format!("SELECT {}|1{}", open.repeat(depth), close.repeat(depth));
            assert_eq!(line(&at(&sql), "at"), Some("too large"), "{open}");
        }
        // The deepest that is parsed, on the smallest stack a macOS thread gets.
        let sql = format!("SELECT * FROM customers c WHERE {}|", open.repeat(parser::MAX_DEPTH));
        let run = move || at(&sql);
        let small = std::thread::Builder::new().stack_size(512 * 1024).spawn(run);
        let found = small.unwrap().join().unwrap();
        assert_ne!(line(&found, "at"), Some("too large"), "{open}");
    }
    let sql = format!("SELECT {} c.| FROM customers c", "CASE WHEN ".repeat(50_000));
    check(&sql, &[("of", "c = c = customers (id, name, email)")]);
    assert!(started.elapsed().as_secs() < 20);
}

#[test]
fn a_statement_past_a_megabyte_is_not_parsed() {
    let sql = format!("SELECT c.| FROM customers c WHERE id IN ({}1)", "1, ".repeat(400_000));
    check(&sql, &[("at", "too large")]);
    let short = format!("SELECT 1 /* {} */; SELECT c.| FROM customers c", "x".repeat(2_000_000));
    check(&short, &[("of", "c = c = customers (id, name, email)")]);
}

#[test]
fn results_that_would_grow_without_end_are_cut() {
    let started = Instant::now();
    let mut doubling = String::from("WITH t0 AS (SELECT * FROM orders)");
    let mut chain = doubling.clone();
    for n in 1..1_000 {
        let _ = write!(doubling, ", t{n} AS (SELECT * FROM t{0} a, t{0} b)", n - 1);
        let _ = write!(chain, ", t{n} AS (SELECT id FROM t0)");
    }
    let found = at(&format!("{doubling} SELECT x.| FROM t999 x"));
    assert!(found.len() < 100_000_000);
    at(&format!("{chain} SELECT x.| FROM t999 x"));
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

#[test]
fn a_newer_request_stops_the_work() {
    let sql = "SELECT id FROM customers";
    let input = whole(sql);
    let catalog = catalog();
    for allowed in 0..2 {
        let asked = std::cell::Cell::new(0);
        let cancelled = || asked.replace(asked.get() + 1) >= allowed;
        assert!(analyze(sql, &input, None, catalog, &MySql::default(), &cancelled).is_none());
    }
}

#[test]
fn the_first_term_of_a_query_is_found_without_one() {
    let tree = Tree { queries: vec![Query::default()], ..Tree::default() };
    assert_eq!(tree.first_block(0), None);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]

    #[test]
    fn any_text_and_cursor_is_accepted(
        text in prop_oneof![
            ".{0,60}",
            "((SELECT|FROM|JOIN|LEFT|ON|USING|WITH|RECURSIVE|AS|UNION|WHERE|GROUP|ORDER|BY|LIMIT\
             |INSERT|INTO|VALUES|UPDATE|SET|DELETE|TABLE|LATERAL|CASE|IN|EXISTS|INTERVAL|OVER\
             |WINDOW|CREATE|BEGIN|CALL|EXPLAIN|NATURAL|DUPLICATE|KEY|CAST\\(|AGAINST\\(|ROW\\(\
             |customers|orders|c|id|\\*|\\.|,|\\(|\\)|=|;|'a'|`a`|`|1|@x|/\\*!|\\*/)[ .]?){0,40}",
        ],
        place in 0_usize..400,
    ) {
        let cursor = place % (text.len() + 2);
        let dialect = MySql::default();
        let catalog = catalog();
        let once = describe(&text, cursor, &dialect, Some("shop"), catalog);
        prop_assert_eq!(&once, &describe(&text, cursor, &dialect, Some("shop"), catalog));
        if let Some(input) = parser::at_cursor(&text, cursor, &dialect) {
            let cursor = text.floor_char_boundary(cursor);
            prop_assert!(input.typed.replace.start <= cursor && cursor <= input.typed.replace.end);
            prop_assert!(text.get(input.typed.replace.range()).is_some());
        }
    }
}
