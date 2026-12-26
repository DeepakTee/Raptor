//! Where the columns of a result come from (M7-1), on every version.

use raptor_db::{Limits, Origin, ResultPart, RunId, Session, SourceColumn, Statement, block_on};

use crate::{postgres, sessions};

/// Runs a statement and returns the origins of its columns, as the server sent
/// them and as they turn out to be. `-` is none.
fn origins(session: &mut dyn Session, text: &str) -> (Vec<Option<Origin>>, String) {
    // More than any of these returns.
    let (sender, parts) = async_channel::unbounded();
    let statement = Statement {
        run: RunId(1),
        text: text.into(),
        row_limit: Default::default(),
        counted: false,
    };
    block_on(session.run(statement, Limits::default(), sender))
        .unwrap_or_else(|e| panic!("{text}: {e}"));
    let mut columns = None;
    while let Ok(part) = parts.try_recv() {
        if let ResultPart::Columns(found) = part {
            columns = Some(found);
        }
    }
    let sent: Vec<_> = columns.unwrap_or_default().into_iter().map(|c| c.origin).collect();
    let known: Vec<_> = sent.iter().flatten().cloned().collect();
    let mut names = block_on(session.origins(&known)).unwrap().into_iter();
    let names = sent.iter().map(|origin| {
        let found = origin.as_ref().and_then(|_| names.next().unwrap());
        found.map_or("-".to_owned(), |SourceColumn { schema, table, column }| {
            format!("{schema}.{table}.{column}")
        })
    });
    let names = names.collect::<Vec<_>>().join(" ");
    (sent, names)
}

fn check(server: &str, session: &mut dyn Session, text: &str, expected: &str) {
    assert_eq!(origins(session, text).1, expected, "{server}: {text}");
}

/// The same everywhere.
const EVERYWHERE: &[(&str, &str)] = &[
    ("SELECT id, o.total AS t FROM shop.orders o", "shop.orders.id shop.orders.total"),
    (
        "SELECT a.id, b.id AS id FROM shop.orders a JOIN shop.orders b ON a.id = b.id",
        "shop.orders.id shop.orders.id",
    ),
    (
        "SELECT id + 0, COUNT(*), MAX(id), COALESCE(id, 1), 7 FROM shop.orders GROUP BY id",
        "- - - - -",
    ),
    ("SELECT (SELECT c.name FROM shop.customers c WHERE c.id = o.id) FROM shop.orders o", "-"),
    ("SELECT id FROM shop.orders UNION SELECT id FROM shop.customers", "-"),
    ("SELECT id FROM shop.orders UNION ALL SELECT id FROM shop.customers", "-"),
    ("SELECT DISTINCT customer_id FROM shop.orders ORDER BY 1", "shop.orders.customer_id"),
    ("SELECT x.a FROM (SELECT id + 1 AS a FROM shop.orders) x", "-"),
    ("SELECT x.id FROM (SELECT id FROM shop.orders) x", "shop.orders.id"),
    ("SELECT x.id FROM (SELECT id FROM shop.orders LIMIT 5) x", "shop.orders.id"),
    (
        "SELECT x.a FROM (SELECT id AS a FROM shop.orders UNION SELECT id FROM shop.customers) x",
        "-",
    ),
];

const WITH: &[(&str, &str)] = &[
    ("WITH c AS (SELECT id FROM shop.orders) SELECT id AS b FROM c", "shop.orders.id"),
    (
        "WITH RECURSIVE c AS (SELECT id AS a FROM shop.orders WHERE id = 1 \
         UNION ALL SELECT a + 1 FROM c WHERE a < 3) SELECT a FROM c",
        "-",
    ),
];

#[test]
fn mysql_names_the_table_behind_a_name() {
    for server in sessions::VERSIONS {
        let mut session = sessions::connect(server, &sessions::spec()).unwrap();
        let session = &mut *session;
        for (text, expected) in EVERYWHERE.iter().chain(WITH) {
            check(server, session, text, expected);
        }
        // Whichever way the server works a view out, it names the view.
        for how in ["MERGE", "TEMPTABLE"] {
            let view = format!("CREATE OR REPLACE ALGORITHM={how} VIEW lab.origins_view AS");
            sessions::run(session, &format!("{view} SELECT id AS v FROM shop.orders")).unwrap();
            check(server, session, "SELECT x.v AS w FROM lab.origins_view x", "lab.origins_view.v");
        }
        sessions::run(session, "DROP VIEW lab.origins_view").unwrap();
        // Behind a derived table or a CTE, it sends the real table, but the name that
        // the column has in there. So the text has to confirm it (ORG-3).
        for text in [
            "SELECT x.id FROM (SELECT customer_id AS id FROM shop.orders) x",
            "WITH x AS (SELECT customer_id AS id FROM shop.orders) SELECT id FROM x",
        ] {
            check(server, session, text, "shop.orders.id");
        }
        // The name as it is written in the table.
        check(server, session, "SELECT ID FROM shop.orders", "shop.orders.id");
        check(server, session, "SELECT 1 AS a FROM DUAL", "-");
        check(server, session, "SHOW TABLES FROM shop", "-");
    }
}

#[test]
fn a_temporary_table_of_mysql_is_not_taken_for_the_one_it_hides() {
    for server in sessions::VERSIONS {
        let mut session = sessions::connect(server, &sessions::spec()).unwrap();
        let session = &mut *session;
        let text = "SELECT id FROM shop.customers";
        let (before, name) = origins(session, text);
        assert_eq!(name, "shop.customers.id", "{server}");
        sessions::run(session, "CREATE TEMPORARY TABLE shop.customers (id INT)").unwrap();
        let (hidden, name) = origins(session, text);
        assert_eq!(hidden, before, "{server} sends the same");
        assert_eq!(name, "-", "{server}");
        sessions::run(session, "DROP TEMPORARY TABLE shop.customers").unwrap();
        check(server, session, text, "shop.customers.id");
    }
}

#[test]
fn a_user_who_may_read_one_column_gets_an_answer_or_none() {
    let mut session = sessions::connect("MYSQL84", &sessions::login(crate::lab::READER)).unwrap();
    let session = &mut *session;
    check("MYSQL84", session, "SELECT id FROM shop.customers", "shop.customers.id");
    let (sent, _) = origins(session, "SELECT id FROM shop.orders");
    assert!(sent[0].is_some());
}

#[test]
fn postgresql_sends_numbers_that_are_looked_up() {
    for server in postgres::VERSIONS {
        let mut session = postgres::connect(server);
        let session = &mut *session;
        for (text, expected) in EVERYWHERE.iter().chain(WITH) {
            check(server, session, text, expected);
        }
        let run = |session: &mut dyn Session, text: &str| drop(origins(session, text));
        check(server, session, "SELECT x.id AS w FROM shop.paid_orders x", "shop.paid_orders.id");
        check(
            server,
            session,
            "SELECT x.id FROM (SELECT customer_id AS id FROM shop.orders) x",
            "shop.orders.customer_id",
        );
        check(server, session, "SELECT ctid FROM shop.orders", "-");
        check(
            server,
            session,
            "SELECT \"Mixed Case\" FROM shop.\"group\"",
            "shop.group.Mixed Case",
        );
        // Everything here is gone at the end.
        run(session, "BEGIN");
        run(session, "CREATE TABLE shop.parent (a int, b int)");
        run(session, "CREATE TABLE shop.child (c int) INHERITS (shop.parent)");
        run(session, "INSERT INTO shop.child VALUES (1, 2, 3)");
        check(server, session, "SELECT b FROM shop.parent", "shop.parent.b");
        check(server, session, "SELECT b FROM shop.child", "shop.child.b");
        check(server, session, "DELETE FROM shop.child RETURNING a", "shop.child.a");
        // A renamed table is still the same, and a column that is gone is none.
        let (sent, _) = origins(session, "SELECT a, b FROM shop.parent");
        run(session, "ALTER TABLE shop.parent RENAME TO other");
        run(session, "ALTER TABLE shop.other DROP COLUMN b");
        let sent: Vec<_> = sent.into_iter().flatten().collect();
        let found = block_on(session.origins(&sent)).unwrap();
        assert_eq!(found[0].as_ref().unwrap().table, "other", "{server}");
        assert_eq!(found[1], None, "{server}");
        // A temporary table hides another one, in a schema of its own.
        run(session, "CREATE TEMPORARY TABLE customers (id int)");
        let (_, name) = origins(session, "SELECT id FROM customers");
        assert!(name.starts_with("pg_temp_") && name.ends_with(".customers.id"), "{name}");
        run(session, "ROLLBACK");
    }
    for server in ["PG14", "PG18"] {
        let mut session = postgres::connect(server);
        let session = &mut *session;
        origins(session, "BEGIN");
        origins(session, "CREATE TABLE shop.whole (a int) PARTITION BY LIST (a)");
        origins(session, "CREATE TABLE shop.piece PARTITION OF shop.whole FOR VALUES IN (1)");
        check(server, session, "SELECT a FROM shop.whole", "shop.whole.a");
        check(server, session, "SELECT a FROM shop.piece", "shop.piece.a");
        origins(session, "ROLLBACK");
    }
}
