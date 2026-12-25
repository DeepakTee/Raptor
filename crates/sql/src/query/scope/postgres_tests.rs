use std::sync::LazyLock;

use proptest::prelude::*;
use raptor_catalog::test_support::{shop_and_billing, snapshot};

use super::*;
use crate::{Language, TokenKind, postgres::Postgres};

/// What the parser knows only for PostgreSQL. Each is complete and correct.
const CONSTRUCTS: &[&str] = &[
    // Selects
    "SELECT DISTINCT ON (o.status, o.id) o.id, o.total::text AS t FROM orders o ORDER BY o.status",
    "SELECT id FROM orders ORDER BY total DESC NULLS LAST, id LIMIT 5 OFFSET 2",
    "SELECT id FROM orders OFFSET 2 ROWS FETCH FIRST 5 ROWS ONLY",
    "SELECT id FROM orders o WHERE total > 1 FOR NO KEY UPDATE OF o SKIP LOCKED",
    "SELECT status, count(*) FILTER (WHERE total > 5) AS n FROM orders GROUP BY ROLLUP (status)",
    "SELECT status FROM orders GROUP BY GROUPING SETS ((status), (id, total), ())",
    "SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY total) FROM orders",
    "SELECT rank() OVER (PARTITION BY status ORDER BY id ROWS UNBOUNDED PRECEDING) FROM orders",
    "SELECT rank() OVER w FROM orders WINDOW w AS (PARTITION BY status)",
    "SELECT 1 AS select, 2 two",
    // Sources
    "SELECT * FROM ONLY orders AS o (a, b) JOIN LATERAL (SELECT o.a) x ON true",
    "SELECT * FROM generate_series(1, 10) AS g (n), unnest(ARRAY[1, 2]) WITH ORDINALITY u (a, b)",
    "SELECT x.a FROM json_to_recordset('[]') AS x (a int, b numeric(10, 2))",
    "SELECT v.a FROM (VALUES (1, 'x'), (2, 'y')) AS v (a, b)",
    "SELECT * FROM customers FULL JOIN orders USING (id) CROSS JOIN products",
    "VALUES (1, 2), (3, 4)",
    // Expressions
    "SELECT data->'a'->>'b', data #>> '{a,b}', tags[1], tags[1:2], (c).name FROM customers c",
    "SELECT x::numeric(10, 2), y::double precision, z::timestamp with time zone, w::text[] FROM t",
    "SELECT id FROM orders WHERE total BETWEEN 1 AND 2 AND status ILIKE 'a%' ESCAPE '!'",
    "SELECT id FROM orders WHERE id = ANY (ARRAY[1, 2]) AND total IS NOT DISTINCT FROM 5",
    "SELECT id FROM orders WHERE id = ANY (SELECT id FROM customers) OR total NOTNULL",
    "SELECT created_at AT TIME ZONE 'UTC', interval '1 day', timestamp with time zone 'now' FROM orders",
    "SELECT make_interval(days => 1), extract(epoch FROM created_at), current_user FROM orders",
    "SELECT overlay(name PLACING 'x' FROM 1 FOR 2), CAST(id AS varchar(5)) FROM customers",
    "SELECT name COLLATE \"C\", E'a\\'b', $$ it's $$, $1 FROM customers",
    // CTEs
    "WITH t AS MATERIALIZED (SELECT id FROM orders) SELECT * FROM t",
    "WITH gone AS (DELETE FROM orders o USING customers c WHERE o.customer_id = c.id \
     RETURNING o.id, c.name) SELECT g.name FROM gone g",
    "WITH made AS (INSERT INTO customers (name) VALUES ('a') RETURNING *) SELECT m.id FROM made m",
    // Changes
    "INSERT INTO customers AS c (id, name) VALUES (1, 'a'), (2, 'b') ON CONFLICT (id) WHERE id > 1 \
     DO UPDATE SET name = excluded.name, email = c.email WHERE c.id > 1 RETURNING c.id AS made",
    "INSERT INTO customers (id) SELECT o.id FROM orders o ON CONFLICT DO NOTHING",
    "INSERT INTO customers (id) VALUES (1) ON CONFLICT ON CONSTRAINT pk DO NOTHING RETURNING *",
    "INSERT INTO customers DEFAULT VALUES",
    "UPDATE ONLY orders AS o SET total = 0, (status, id) = ('new', 1) FROM customers c \
     WHERE o.customer_id = c.id RETURNING o.id, c.name",
    "DELETE FROM orders o USING customers c WHERE o.customer_id = c.id RETURNING *",
    "MERGE INTO orders o USING customers c ON o.customer_id = c.id \
     WHEN MATCHED AND c.id > 1 THEN UPDATE SET total = 0 WHEN MATCHED THEN DELETE \
     WHEN NOT MATCHED THEN INSERT (id, total) VALUES (c.id, 1)",
    // Others
    "EXPLAIN (ANALYZE, BUFFERS) SELECT id FROM orders",
    "EXPLAIN ANALYZE VERBOSE SELECT id FROM orders",
    "CREATE MATERIALIZED VIEW v AS SELECT id FROM orders",
    "SELECT id INTO TEMP TABLE copy FROM orders",
];

fn catalog() -> &'static CatalogSnapshot {
    static CATALOG: LazyLock<CatalogSnapshot> = LazyLock::new(|| snapshot(shop_and_billing()));
    &CATALOG
}

fn at(sql: &str) -> String {
    let cursor = sql.find('|').unwrap_or(sql.len());
    describe(&sql.replacen('|', "", 1), cursor, &Postgres::default(), Some("shop"), catalog())
}

fn line<'a>(description: &'a str, label: &str) -> Option<&'a str> {
    description.lines().find_map(|l| l.strip_prefix(label)?.strip_prefix(": "))
}

#[test]
fn every_construct_is_understood_whole() {
    let dialect = Postgres::default();
    let mut wrong = Vec::new();
    for sql in CONSTRUCTS {
        let tokens = dialect.tokens(sql);
        let input = parser::whole(sql, &tokens, Span::new(0, sql.len()), Grammar::Postgres);
        let tree = parser::parse(sql, &input);
        if tree.gaps > 0 {
            wrong.push(format!("{} gaps: {sql}", tree.gaps));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_construct_is_accepted_cut_off_anywhere() {
    let mut wrong = Vec::new();
    for sql in CONSTRUCTS {
        for token in Postgres::default().tokens(sql) {
            for end in [token.span.start, token.span.end] {
                let cut = &sql[..end];
                let ends_open = token.kind != TokenKind::Whitespace && end == token.span.end;
                if !ends_open && line(&at(cut), "gaps").is_some() {
                    wrong.push(format!("{}: {cut}", line(&at(cut), "gaps").unwrap_or_default()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn deep_nesting_fits_a_small_stack() {
    for open in ["(", "(SELECT * FROM ", "f(", "ARRAY[(", "count(*) FILTER (WHERE ", "x IN ("] {
        let pairs = open.matches(['(', '[']).count();
        let sql =
            format!("SELECT * FROM customers c WHERE {}|", open.repeat(parser::MAX_DEPTH / pairs));
        let small = std::thread::Builder::new().stack_size(512 * 1024).spawn(move || at(&sql));
        assert_ne!(line(&small.unwrap().join().unwrap(), "at"), Some("too large"), "{open}");
    }
    // Brackets nest too.
    at(&format!("SELECT {}|", "ARRAY[".repeat(100_000)));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]

    #[test]
    fn any_text_and_cursor_is_accepted(
        text in prop_oneof![
            ".{0,60}",
            "((SELECT|DISTINCT|ON|FROM|JOIN|LEFT|USING|WITH|AS|UNION|WHERE|GROUP|ORDER|BY|LIMIT\
             |OFFSET|FETCH|FOR|INSERT|INTO|VALUES|UPDATE|SET|DELETE|MERGE|WHEN|THEN|RETURNING\
             |CONFLICT|DO|LATERAL|ONLY|CASE|IN|EXISTS|ANY|OVER|FILTER|WITHIN|AT|TIME|ZONE|ARRAY\
             |EXPLAIN|COPY|TABLESAMPLE|ROWS|customers|orders|c|id|\\*|\\.|,|\\(|\\)|\\[|\\]|::|=>\
             |=|;|'a'|\"a\"|\"|1|\\$1|\\$\\$)[ .]?){0,40}",
        ],
        cursor in 0_usize..200,
    ) {
        let dialect = Postgres::default();
        let cursor = text.floor_char_boundary(cursor.min(text.len()));
        let _ = describe(&text, cursor, &dialect, Some("shop"), catalog());
        for found in dialect.diagnose(&text, Some("shop"), catalog()) {
            prop_assert!(text.get(found.span.range()).is_some());
        }
    }
}
