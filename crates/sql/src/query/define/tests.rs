use std::sync::LazyLock;

use raptor_catalog::{
    CatalogDelta, CatalogSnapshot, ObjectDef, ObjectKind, ObjectName, SchemaChange, SchemaDef,
    SchemaNames, ServerSettings, ServerVersion,
    test_support::{shop_and_billing, snapshot, table},
};

use crate::{Definition, Language, mysql::MySql, postgres::Postgres};

fn routine(kind: ObjectKind, name: &str, variant: &str) -> ObjectDef {
    ObjectDef { variant: variant.into(), ..ObjectDef::new(kind, name) }
}

fn schema(name: &str, objects: Vec<ObjectDef>) -> SchemaChange {
    SchemaChange::Structure(SchemaDef { name: name.into(), objects, ..SchemaDef::default() })
}

/// `shop` and `billing`, and a schema `more` with views, routines and a few traps.
fn more() -> CatalogDelta {
    let mut delta = shop_and_billing();
    let view = ObjectDef { kind: ObjectKind::View, ..table("paid", &[("id", "bigint")]) };
    delta.changes.push(schema(
        "more",
        vec![
            view,
            table("o", &[("id", "bigint"), ("wrong", "int")]),
            table("x", &[("id", "bigint"), ("total", "int")]),
            table("odd", &[("total", "int"), ("Count", "int"), ("status", "int")]),
            routine(ObjectKind::Procedure, "refresh", ""),
            routine(ObjectKind::Function, "tax", ""),
            routine(ObjectKind::Function, "count", ""),
            routine(ObjectKind::Function, "twice", "integer"),
            routine(ObjectKind::Function, "twice", "text"),
        ],
    ));
    delta
}

static MYSQL: LazyLock<CatalogSnapshot> = LazyLock::new(|| snapshot(more()));

/// The same, where `more` is called `public` and `billing` also has `orders`.
static POSTGRES: LazyLock<CatalogSnapshot> = LazyLock::new(|| {
    let mut delta = more();
    for change in &mut delta.changes {
        if let SchemaChange::Structure(schema) = change
            && schema.name == "more"
        {
            schema.name = "public".into();
        }
    }
    delta.changes.push(schema(
        "pg_catalog",
        vec![table("pg_class", &[("relname", "name")]), routine(ObjectKind::Function, "count", "")],
    ));
    delta.changes.push(schema("late", vec![table("products", &[("late", "int")])]));
    delta.settings =
        Some(ServerSettings { version: ServerVersion::new(17, 0, 0), ..Default::default() });
    snapshot(delta)
});

/// What the name at `|` stands for: `^` if it is the place with that mark, a dotted
/// name, or nothing.
fn found(language: &dyn Language, current: &str, catalog: &CatalogSnapshot, sql: &str) -> String {
    let mark = sql.replace('|', "").find('^');
    let text = sql.replace('^', "");
    let cursor = text.find('|').expect("a cursor");
    let text = text.replace('|', "");
    match language.define(&text, cursor, Some(current), catalog) {
        None => String::new(),
        Some(Definition::Place(span)) if Some(span.start) == mark => "^".into(),
        Some(Definition::Place(span)) => format!("{} at {}", &text[span.range()], span.start),
        Some(Definition::Object { schema, object, column }) => {
            let column = column.map(|column| format!(".{column}")).unwrap_or_default();
            format!("{schema}.{}{column}", object.name)
        }
    }
}

fn mysql(cases: &[(&str, &str)]) {
    for (sql, expected) in cases {
        assert_eq!(found(&MySql::default(), "shop", &MYSQL, sql), *expected, "MySQL: {sql}");
    }
}

fn postgres(cases: &[(&str, &str)]) {
    let language = Postgres::new(POSTGRES.settings());
    for (sql, expected) in cases {
        assert_eq!(found(&language, "shop", &POSTGRES, sql), *expected, "PostgreSQL: {sql}");
    }
}

fn both(cases: &[(&str, &str)]) {
    mysql(cases);
    postgres(cases);
}

#[test]
fn tables_and_columns_are_in_the_catalog() {
    both(&[
        ("SELECT * FROM ord|ers", "shop.orders"),
        ("SELECT * FROM |orders", "shop.orders"),
        ("SELECT * FROM orders|", "shop.orders"),
        ("SELECT * FROM orders| WHERE id = 1; SELECT 1", "shop.orders"),
        ("SELECT 1; SELECT * FROM billing.inv|oices", "billing.invoices"),
        ("SELECT * FROM bill|ing.invoices", ""),
        ("SELECT to|tal FROM orders", "shop.orders.total"),
        ("SELECT o.to|tal FROM orders o", "shop.orders.total"),
        ("SELECT orders.to|tal FROM orders", "shop.orders.total"),
        ("SELECT ord|ers.total FROM orders", "shop.orders"),
        ("SELECT shop.ord|ers.total FROM orders", "shop.orders"),
        ("SELECT shop.orders.to|tal FROM orders", "shop.orders.total"),
        ("SELECT sh|op.orders.total FROM orders", ""),
        ("SELECT ord|ers.* FROM orders", "shop.orders"),
        ("SELECT id FROM orders WHERE sta|tus = 'new'", "shop.orders.status"),
        (
            "SELECT id FROM orders o JOIN billing.invoices i ON o.id = i.ord|er_id",
            "billing.invoices.order_id",
        ),
        ("INSERT INTO ord|ers (id) VALUES (1)", "shop.orders"),
        ("INSERT INTO orders (id, to|tal) VALUES (1, 2)", "shop.orders.total"),
        ("INSERT INTO orders (id) SELECT i|d FROM customers", "shop.customers.id"),
        ("UPDATE orders SET to|tal = 0", "shop.orders.total"),
        ("DELETE FROM ord|ers WHERE id = 1", "shop.orders"),
        ("DELETE FROM orders WHERE i|d = 1", "shop.orders.id"),
        ("DROP TABLE ord|ers", "shop.orders"),
        ("CREATE VIEW v AS SELECT to|tal FROM orders", "shop.orders.total"),
        ("EXPLAIN SELECT to|tal FROM orders", "shop.orders.total"),
    ]);
    mysql(&[
        ("SELECT * FROM more.pa|id", "more.paid"),
        ("SELECT TO|TAL FROM orders", "shop.orders.total"),
        ("SELECT `to|tal` FROM `orders`", "shop.orders.total"),
        ("SELECT * FROM ORD|ERS", ""),
        ("INSERT INTO orders SET to|tal = 1", "shop.orders.total"),
        ("UPDATE orders o JOIN customers c ON 1 SET na|me = 'a'", "shop.customers.name"),
        ("DESCRIBE ord|ers", "shop.orders"),
        ("TRUNCATE ord|ers", "shop.orders"),
    ]);
    postgres(&[
        ("SELECT * FROM pa|id", "public.paid"),
        ("SELECT TO|TAL FROM ORDERS", "shop.orders.total"),
        ("SELECT \"to|tal\" FROM orders", "shop.orders.total"),
        ("SELECT \"TO|TAL\" FROM orders", ""),
        ("SELECT \"Cou|nt\" FROM odd", "public.odd.Count"),
        ("SELECT cou|nt FROM odd", ""),
        ("SELECT rel|name FROM pg_class", "pg_catalog.pg_class.relname"),
        ("UPDATE orders SET (id, to|tal) = (1, 2)", "shop.orders.total"),
        ("UPDATE orders o SET total = c.i|d FROM customers c", "shop.customers.id"),
        ("INSERT INTO orders (id) VALUES (1) RETURNING to|tal", "shop.orders.total"),
        ("INSERT INTO orders (id) VALUES (1) ON CONFLICT (i|d) DO NOTHING", "shop.orders.id"),
        (
            "INSERT INTO orders (id) VALUES (1) ON CONFLICT (id) DO UPDATE SET total = excluded.to|tal",
            "shop.orders.total",
        ),
        (
            "INSERT INTO orders (id) VALUES (1) ON CONFLICT (id) DO UPDATE SET total = exc|luded.total",
            "",
        ),
        (
            "MERGE INTO orders o USING customers c ON o.id = c.id WHEN MATCHED THEN UPDATE SET to|tal = 0",
            "shop.orders.total",
        ),
    ]);
}

#[test]
fn aliases_ctes_and_derived_tables_are_in_the_text() {
    both(&[
        ("SELECT o|.total FROM orders ^o", "^"),
        ("SELECT o|.* FROM orders AS ^o", "^"),
        ("SELECT * FROM orders ^o|", "^"),
        ("SELECT * FROM orders ^o JOIN customers c ON c.id = o|.customer_id", "^"),
        ("WITH ^x AS (SELECT 1 AS a) SELECT * FROM x|", "^"),
        ("WITH ^x| AS (SELECT 1 AS a) SELECT * FROM x", "^"),
        ("WITH ^x AS (SELECT 1 AS a) SELECT x|.a FROM x", "^"),
        ("WITH x AS (SELECT 1 AS a) SELECT y|.a FROM x ^y", "^"),
        ("WITH x AS (SELECT 1 AS ^a) SELECT x.a| FROM x", "^"),
        ("WITH x (^b) AS (SELECT 1 AS a) SELECT b| FROM x", "^"),
        ("WITH ^x AS (SELECT 1 AS a), y AS (SELECT * FROM x|) SELECT * FROM y", "^"),
        (
            "WITH RECURSIVE ^n AS (SELECT 1 AS i UNION ALL SELECT i + 1 FROM n|) SELECT i FROM n",
            "^",
        ),
        ("SELECT d|.a FROM (SELECT 1 AS a) ^d", "^"),
        ("SELECT d.a| FROM (SELECT 1 AS ^a) d", "^"),
        ("SELECT d.to|tal FROM (SELECT o.^total FROM orders o) d", "^"),
        ("SELECT d.b| FROM (SELECT total FROM orders) AS d (^b)", "^"),
        // A star brings the column along, so the table introduces it.
        ("SELECT d.to|tal FROM (SELECT * FROM orders) d", "shop.orders.total"),
        ("WITH x AS (SELECT o.* FROM orders o) SELECT to|tal FROM x", "shop.orders.total"),
        ("SELECT total AS ^t FROM orders ORDER BY t|", "^"),
        ("SELECT total AS ^t FROM orders GROUP BY t|", "^"),
        ("SELECT id AS ^a FROM orders UNION SELECT id FROM customers ORDER BY a|", "^"),
        ("SELECT (SELECT o|.total) FROM orders ^o", "^"),
    ]);
    mysql(&[
        ("SELECT COUNT(*) AS ^n FROM orders HAVING n| > 1", "^"),
        ("DELETE o| FROM orders ^o JOIN customers c ON 1", "^"),
        ("DELETE FROM o| USING orders ^o JOIN customers c ON 1", "^"),
        ("DELETE FROM ord|ers USING orders JOIN customers c ON 1", "shop.orders"),
        ("INSERT INTO orders (id) VALUES (1) AS ^n ON DUPLICATE KEY UPDATE total = n|.id", "^"),
        ("INSERT INTO orders (^id) VALUES (1) AS n ON DUPLICATE KEY UPDATE total = n.id|", "^"),
    ]);
    postgres(&[
        ("SELECT count(o|) FROM orders ^o", "^"),
        ("SELECT g|.n FROM generate_series(1, 3) AS ^g (n)", "^"),
        ("SELECT n| FROM generate_series(1, 3) AS g (^n)", "^"),
        ("WITH gone AS (DELETE FROM orders RETURNING ^id) SELECT i|d FROM gone", "^"),
        ("SELECT COUNT(*) AS n FROM orders HAVING n| > 1", ""),
        ("INSERT INTO orders AS ^o (id) VALUES (1) RETURNING o|.id", "^"),
    ]);
}

#[test]
fn routines_are_in_the_catalog() {
    mysql(&[
        ("CALL more.ref|resh(1)", "more.refresh"),
        ("CALL ref|resh(1)", ""),
        ("SELECT more.ta|x(total) FROM orders", "more.tax"),
        ("SELECT more.tax(to|tal) FROM orders", "shop.orders.total"),
        ("SELECT mo|re.tax(1)", ""),
        // The server's own, and a name that is no function.
        ("SELECT cou|nt(1)", ""),
        ("SELECT more.count|(1)", "more.count"),
        ("SELECT more.refresh|(1)", ""),
        ("CALL more.tax|(1)", ""),
    ]);
    postgres(&[
        ("SELECT ta|x(1)", "public.tax"),
        ("SELECT * FROM ta|x(1) t", "public.tax"),
        ("SELECT cou|nt(*) FROM orders", ""),
        ("CALL ref|resh()", "public.refresh"),
        // Two with other arguments.
        ("SELECT twi|ce(1)", ""),
        ("SELECT public.twi|ce(1)", ""),
    ]);
}

#[test]
fn the_nearest_name_hides_the_others() {
    both(&[
        // An alias hides a table, and a CTE does too.
        ("SELECT o|.id FROM customers ^o", "^"),
        ("SELECT orders|.name FROM customers ^orders", "^"),
        ("SELECT orders.na|me FROM customers orders", "shop.customers.name"),
        ("WITH ^orders AS (SELECT 1 AS id) SELECT * FROM orders|", "^"),
        ("WITH orders AS (SELECT 1 AS ^id) SELECT i|d FROM orders", "^"),
        ("WITH orders AS (SELECT 1 AS id) SELECT to|tal FROM orders", ""),
        ("WITH orders AS (SELECT 1 AS id) SELECT * FROM shop.ord|ers", "shop.orders"),
        ("WITH orders AS (SELECT id FROM ord|ers) SELECT * FROM orders", "shop.orders"),
        // The inner query comes first.
        ("SELECT * FROM orders o WHERE EXISTS (SELECT 1 FROM customers ^o WHERE o|.id = 1)", "^"),
        ("SELECT * FROM orders WHERE id IN (SELECT i|d FROM customers)", "shop.customers.id"),
        ("SELECT * FROM orders WHERE id IN (SELECT to|tal FROM customers)", "shop.orders.total"),
        (
            "WITH x AS (SELECT 1 AS a) SELECT * FROM (WITH ^x AS (SELECT 2 AS a) SELECT * FROM x|) d",
            "^",
        ),
        // A derived table does not see its neighbors.
        ("SELECT * FROM orders o, (SELECT o|.id) d", ""),
        ("SELECT * FROM orders ^o, LATERAL (SELECT o|.id) d", "^"),
    ]);
    // Without a schema this would be the table `o` of `more`.
    mysql(&[("DELETE FROM o| USING customers ^o", "^")]);
    postgres(&[
        ("DELETE FROM orders USING customers ^o WHERE o|.id = 1", "^"),
        ("SELECT * FROM o|", "public.o"),
    ]);
}

#[test]
fn nothing_is_said_if_two_things_fit() {
    both(&[
        ("SELECT i|d FROM orders, customers", ""),
        ("SELECT i|d FROM orders JOIN customers USING (id)", ""),
        ("SELECT * FROM orders JOIN customers USING (i|d)", ""),
        ("SELECT a|.id FROM orders a, customers a", ""),
        ("SELECT d.i|d FROM (SELECT o.id, c.id FROM orders o, customers c) d", ""),
        ("SELECT id AS total, total FROM orders ORDER BY to|tal", ""),
        ("SELECT id AS total FROM orders GROUP BY to|tal", ""),
        ("SELECT id AS a, total AS a FROM orders ORDER BY a|", ""),
        // Both mean the same column.
        ("SELECT o.total AS ^total FROM orders o ORDER BY to|tal", "^"),
        ("SELECT total FROM orders ORDER BY to|tal", "shop.orders.total"),
    ]);
    mysql(&[
        (
            "INSERT INTO orders (id) SELECT id FROM customers ON DUPLICATE KEY UPDATE total = i|d",
            "",
        ),
        (
            "INSERT INTO orders (id) SELECT id FROM customers ON DUPLICATE KEY UPDATE i|d = 1",
            "shop.orders.id",
        ),
        (
            "INSERT INTO orders (id) SELECT id FROM customers ON DUPLICATE KEY UPDATE id = to|tal",
            "shop.orders.total",
        ),
        (
            "WITH orders AS (SELECT 1 AS id) UPDATE orders JOIN customers c ON 1 SET orders.i|d = 1",
            "",
        ),
        ("SELECT total AS a FROM orders HAVING (SELECT a| FROM customers)", ""),
    ]);
    postgres(&[
        ("INSERT INTO orders (id) VALUES (1) ON CONFLICT (id) DO UPDATE SET total = to|tal", ""),
        // The server names the second column of the result `count` as well.
        ("SELECT id, count(*) FROM odd o ORDER BY cou|nt", ""),
    ]);
}

#[test]
fn nothing_is_said_if_the_name_is_not_certain() {
    both(&[
        ("SELECT * FROM nothi|ng", ""),
        ("SELECT nothi|ng FROM orders", ""),
        ("SELECT nothi|ng.id FROM orders", ""),
        ("SELECT to|tal FROM orders, nothing", ""),
        ("SELECT to|tal FROM nothing", ""),
        ("SELECT to|tal", ""),
        ("SELECT |1", ""),
        ("SEL|ECT 1", ""),
        ("SELECT 'or|ders' FROM orders", ""),
        ("SELECT 1 -- ord|ers", ""),
        ("SELECT 1 + | FROM orders", ""),
        ("|", ""),
        // Something that the parser does not understand.
        ("SELECT to|tal FROM orders WHERE ) id", ""),
        // A table that only the session knows.
        ("CREATE TEMPORARY TABLE orders AS SELECT 1 AS id; SELECT * FROM ord|ers", ""),
        ("CREATE TEMPORARY TABLE orders AS SELECT 1 AS id; SELECT to|tal FROM orders", ""),
        ("CREATE TEMPORARY TABLE other AS SELECT * FROM ord|ers", "shop.orders"),
    ]);
    mysql(&[
        ("USE billing; SELECT * FROM ord|ers", ""),
        ("USE billing; SELECT d.to|tal FROM (SELECT * FROM orders) d", ""),
        ("USE billing; SELECT o|.id FROM orders ^o", "^"),
        ("USE billing; SELECT * FROM shop.ord|ers", "shop.orders"),
        ("USE billing; USE shop; SELECT * FROM ord|ers", "shop.orders"),
        ("SELECT * FROM ord|ers; USE billing", "shop.orders"),
        // Its variables look like columns.
        ("CREATE PROCEDURE p(total INT) SELECT to|tal FROM orders", ""),
        ("CREATE PROCEDURE p(total INT) SELECT total FROM ord|ers", "shop.orders"),
        ("CREATE PROCEDURE p() BEGIN DECLARE v INT; SELECT to|tal FROM orders; END", ""),
        ("SELECT id FROM orders LIMIT to|tal", ""),
        ("SET @a = to|tal", ""),
    ]);
    postgres(&[
        ("SET search_path = billing; SELECT * FROM ord|ers", ""),
        ("SET search_path = billing; SELECT * FROM shop.ord|ers", "shop.orders"),
        ("SELECT 1 INTO TEMP orders; SELECT * FROM ord|ers", ""),
        // In no schema that is looked in for sure.
        ("SELECT * FROM invo|ices", ""),
        ("SELECT (c|.address).city FROM customers ^c", "^"),
        ("SELECT id::te|xt FROM orders", ""),
    ]);
}

#[test]
fn nothing_is_said_while_a_schema_is_not_loaded() {
    let objects = vec![ObjectName::new(ObjectKind::Table, "orders")];
    let names = SchemaChange::Names(vec![SchemaNames { name: "shop".into(), objects }]);
    let catalog = snapshot(CatalogDelta { changes: vec![names], ..CatalogDelta::default() });
    let found = |sql| found(&MySql::default(), "shop", &catalog, sql);
    assert_eq!(found("SELECT to|tal FROM orders"), "");
    assert_eq!(found("SELECT total FROM ord|ers"), "shop.orders", "its name is known");
    assert_eq!(found("SELECT o|.total FROM orders ^o"), "^");
}

#[test]
fn without_a_connection_the_text_still_answers() {
    let empty = CatalogSnapshot::default();
    for sql in ["SELECT o|.id FROM orders ^o", "WITH ^x AS (SELECT 1 AS a) SELECT * FROM x|"] {
        assert_eq!(found(&MySql::default(), "shop", &empty, sql), "^", "{sql}");
    }
    assert_eq!(found(&MySql::default(), "shop", &empty, "SELECT * FROM ord|ers"), "");
}
