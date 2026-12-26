//! What each statement does. The table is in `data/postgres_statements.txt`.

use proptest::prelude::*;
use raptor_catalog::ServerSettings;
use raptor_sql::{Language, RowLimit, StatementFacts, StatementKind, postgres::Postgres};

fn inspect(text: &str) -> StatementFacts {
    Postgres::default().inspect(text)
}

#[test]
fn every_statement_type_in_the_manual() {
    let language = Postgres::default();
    let mut count = 0;
    let mut wrong = Vec::new();
    for line in include_str!("data/postgres_statements.txt").lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (kind, sql) = line.split_once(" | ").expect("a line is `kind | statement`");
        let expected = match kind {
            "read" => StatementKind::Read,
            "write" => StatementKind::Write,
            "ddl" => StatementKind::Ddl,
            "session" => StatementKind::Session,
            "unknown" => StatementKind::Unknown,
            _ => panic!("unknown kind in {line}"),
        };
        count += 1;
        assert_eq!(language.split(sql).len(), 1, "{sql}");
        // Case, a trailing delimiter and comments must not matter.
        for text in
            [sql.to_owned(), format!("-- x\n{sql}\n; -- end"), format!("/* x /* y */ */\n\t{sql}")]
        {
            let found = language.classify(&text);
            if found != expected {
                wrong.push(format!("{text}: expected {expected:?}, found {found:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(count > 100, "the table was read");
}

#[test]
fn disguised_writes_are_no_reads() {
    for text in [
        "SELECT 1; DELETE FROM t",
        "SELECT 1 -- x\r; DELETE FROM t",
        "SELECT 'a\\'; DELETE FROM t; --'",
        "SELECT E'a\\'' ; DELETE FROM t",
        "SELECT /* /* */ 1; */ 1; DELETE FROM t",
        "SELECT $a$ $b$ $a$; DELETE FROM t",
        "SELECT 'unfinished",
        "SELECT 1 /* unfinished",
        "SELECT (1",
        "SELECT 1)",
        "\\c other",
        "",
    ] {
        assert!(!inspect(text).allowed_when_read_only(), "{text}");
    }
    // The same text, where `\` is an escape: the quote does not end the text.
    let old = Postgres::new(&ServerSettings {
        sql_modes: vec!["BACKSLASH_ESCAPES".into()],
        ..ServerSettings::default()
    });
    assert_eq!(old.classify(r"SELECT 'a\'; DELETE FROM t; --'"), StatementKind::Read);
}

#[test]
fn changes_to_every_row_are_found_wherever_they_are() {
    for text in [
        "DELETE FROM t",
        "UPDATE t SET a = 1",
        "UPDATE ONLY t SET a = 1",
        "UPDATE t SET a = (SELECT 1 FROM x WHERE x.id = 1)",
        "WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x WHERE a = 1",
        "WITH x AS (SELECT 1 WHERE true) DELETE FROM t",
        "INSERT INTO a WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x",
        "EXPLAIN ANALYZE DELETE FROM t",
        "COPY (DELETE FROM t RETURNING *) TO '/tmp/x'",
        "SELECT 1; DELETE FROM t",
    ] {
        assert!(inspect(text).affects_every_row, "{text}");
    }
    for text in [
        "DELETE FROM t WHERE id = 1",
        "DELETE FROM t USING s WHERE t.id = s.id RETURNING *",
        "WITH x AS (DELETE FROM t WHERE id = 1 RETURNING *) SELECT * FROM x",
        "INSERT INTO t VALUES (1) ON CONFLICT (id) DO UPDATE SET a = 1",
        "SELECT * FROM t FOR UPDATE OF t",
        "SELECT * FROM t FOR NO KEY UPDATE OF t",
        "EXPLAIN DELETE FROM t",
        "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN UPDATE SET a = 1",
    ] {
        assert!(!inspect(text).affects_every_row, "{text}");
    }
}

#[test]
fn a_change_of_the_transaction_mode_is_found() {
    for text in [
        "SET default_transaction_read_only = off",
        "SET SESSION \"default_transaction_read_only\" TO off",
        "SET U&\"d\\0065fault_transaction_read_only\" TO off",
        "SET transaction_read_only TO off",
        "SET TRANSACTION READ WRITE",
        "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
        "BEGIN READ WRITE",
        "START TRANSACTION ISOLATION LEVEL SERIALIZABLE, READ WRITE",
        "RESET ALL",
        "RESET default_transaction_read_only",
        "DISCARD ALL",
        "SELECT set_config('transaction_read_only', 'off', false)",
        "SELECT pg_catalog.\"set_config\"('transaction_read_only', 'off', false)",
    ] {
        assert!(inspect(text).changes_transaction_mode, "{text}");
        assert!(!inspect(text).allowed_when_read_only(), "{text}");
    }
    for text in ["BEGIN", "SET work_mem = '1MB'", "SELECT 'x'", "RESET work_mem", "DISCARD PLANS"] {
        assert!(!inspect(text).changes_transaction_mode, "{text}");
        assert!(inspect(text).allowed_when_read_only(), "{text}");
    }
}

#[test]
fn a_row_limit_applies_only_to_queries_without_their_own() {
    for text in ["SELECT 1", "TABLE t", "SHOW ALL", "SELECT * FROM (SELECT 1 LIMIT 5) x"] {
        assert_eq!(inspect(text).row_limit, RowLimit::Applies, "{text}");
    }
    for text in [
        "SELECT 1 LIMIT 5",
        "(SELECT 1 LIMIT 5)",
        "SELECT 1 FETCH FIRST 5 ROWS ONLY",
        "DELETE FROM t RETURNING *",
        "WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x",
        "EXPLAIN ANALYZE SELECT 1",
    ] {
        assert_eq!(inspect(text).row_limit, RowLimit::Own, "{text}");
    }
}

#[test]
fn passwords_are_noticed() {
    for text in [
        "CREATE ROLE a LOGIN PASSWORD 'x'",
        "ALTER USER a WITH ENCRYPTED PASSWORD 'x'",
        "CREATE USER MAPPING FOR a SERVER b OPTIONS (user 'x', password 'y')",
        "CREATE SUBSCRIPTION s CONNECTION 'host=a password = x' PUBLICATION p",
        "SELECT dblink_connect('host=a password=x')",
        "SELECT dblink_connect('postgresql://a:b@c/d')",
    ] {
        assert!(inspect(text).holds_password, "{text}");
    }
    for text in ["SELECT password FROM t", "SELECT 'password'", "UPDATE t SET password = 'x'"] {
        assert!(!inspect(text).holds_password, "{text}");
    }
}

#[test]
fn what_a_session_keeps_and_follows() {
    for text in ["SET a.b = 1", "CREATE TEMP TABLE t (a int)", "SELECT 1 INTO TEMP t", "LISTEN c"] {
        assert!(inspect(text).keeps_state, "{text}");
    }
    for text in ["SELECT 1", "INSERT INTO t VALUES (1)", "BEGIN", "CREATE TABLE t (a int)"] {
        assert!(!inspect(text).keeps_state, "{text}");
    }
    for text in ["SET search_path = a", "ROLLBACK", "DROP SCHEMA a", "DISCARD ALL", "SELECT f()"] {
        assert!(inspect(text).changes_context, "{text}");
    }
}

proptest! {
    #[test]
    fn a_change_never_reads(
        before in "(SELECT 1; |/\\* x \\*/ |-- x\r|\\(|WITH x AS \\(SELECT 1\\) |)",
        change in "(DELETE FROM t|UPDATE t SET a = 1|INSERT INTO t VALUES \\(1\\)|DROP TABLE t)",
        after in "( RETURNING \\*|\\)| -- x|; SELECT 1|)",
    ) {
        let text = format!("{before}{change}{after}");
        prop_assert!(!inspect(&text).allowed_when_read_only(), "{}", text);
    }

    #[test]
    fn any_text_is_accepted(text in ".{0,80}") {
        let _ = inspect(&text);
        let _ = Postgres::default().split(&text);
    }
}

#[test]
fn a_function_after_parentheses_is_no_alias() {
    for text in [
        "SELECT DISTINCT ON (pid) pg_terminate_backend(pid) FROM pg_stat_activity",
        "SELECT DISTINCT ON (a, (b)) f(a) FROM t",
        "SELECT * FROM (SELECT DISTINCT ON (a) f(a) FROM t) x",
        "SELECT DISTINCT ON (a) over(a) FROM t",
        "SELECT DISTINCT ON (a) filter(a) FROM t",
        "SELECT 1 OPERATOR(pg_catalog.+) f(1)",
        "SELECT 1 FROM t WHERE a IS DISTINCT FROM b OPERATOR(pg_catalog.+) f(1)",
        "SELECT 1 FROM t JOIN u ON a OPERATOR(pg_catalog.=) f(1)",
    ] {
        let facts = inspect(text);
        assert!(!facts.allowed_when_read_only(), "{text}");
        assert!(facts.keeps_state, "{text}");
    }
    let plan = Postgres::default().explainable("SELECT DISTINCT ON (a) f(a) FROM t");
    assert!(plan.unwrap().only_unknown);
}

#[test]
fn a_function_with_a_list_of_columns_is_no_cte() {
    for text in [
        "SELECT * FROM t, dblink('dbname=shop', 'DELETE FROM orders RETURNING id') AS (id int)",
        "SELECT * FROM generate_series(1, 2) WITH ORDINALITY, f(1) AS (id int)",
        "SELECT * FROM t JOIN u ON a = b::timestamp with time zone, f(1) AS (id int)",
        "WITH x AS (SELECT * FROM t, f(1) AS (id int)) SELECT * FROM x",
        "WITH x AS (SELECT 1) SELECT * FROM x, f(1) AS (id int)",
    ] {
        assert!(!inspect(text).allowed_when_read_only(), "{text}");
    }
}

#[test]
fn aliases_and_ctes_with_columns_are_still_reads() {
    for text in [
        "SELECT * FROM (SELECT 1) x (a)",
        "SELECT * FROM t JOIN u USING (id), (SELECT 1) x (a)",
        "SELECT * FROM t JOIN u ON (t.a = u.a) JOIN (SELECT 1) x (a) ON true",
        "SELECT * FROM t, LATERAL (SELECT t.a) x (a)",
        "SELECT * FROM ((SELECT 1) x (a) CROSS JOIN (VALUES (1)) y (b))",
        "SELECT * FROM generate_series(1, 2) x (a), generate_series(1, 2) y (b)",
        "WITH a (x) AS (SELECT 1), b (y) AS (SELECT 2) SELECT * FROM a, b",
        "WITH RECURSIVE a AS (SELECT 1), b (y) AS (SELECT 2) SELECT * FROM a, b",
        "WITH a AS (SELECT * FROM t WHERE x = 1), b (y) AS (SELECT 2) SELECT * FROM a, b",
        "SELECT count(*) FILTER (WHERE a) OVER (ORDER BY b) FROM t",
        "SELECT sum(a) OVER (ORDER BY b) FROM t",
        "SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY a) FILTER (WHERE b) FROM t",
        "SELECT DISTINCT ON (a) lower(b) FROM t",
        "SELECT DISTINCT ON (a) a, b FROM t",
    ] {
        assert_eq!(inspect(text).kind, StatementKind::Read, "{text}");
    }
}
