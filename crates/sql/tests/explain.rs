//! What Explain may send to a server without running anything (EXP-4).

use NoPlan::{Unclear, WrongKind};
use raptor_sql::{Language, NoPlan, StatementKind, mysql::MySql, postgres::Postgres};

/// What would follow our own `EXPLAIN`, if nothing in it can run.
fn plain(language: &dyn Language, text: &str) -> Result<String, NoPlan> {
    let found = language.explainable(text)?;
    if found.may_run { Err(NoPlan::MayRun) } else { Ok(text[found.start..].to_owned()) }
}

#[test]
fn an_explain_in_front_is_replaced() {
    for (text, expected) in [
        ("EXPLAIN ANALYZE DELETE FROM t", "DELETE FROM t"),
        ("explain format=tree analyze UPDATE t SET a = 1", "UPDATE t SET a = 1"),
        ("DESC SELECT 1", "SELECT 1"),
        ("EXPLAIN /* ANALYZE */ (SELECT 1)", "(SELECT 1)"),
    ] {
        assert_eq!(plain(&MySql::default(), text).as_deref(), Ok(expected), "{text}");
    }
    for (text, expected) in [
        ("EXPLAIN ANALYZE DELETE FROM t", "DELETE FROM t"),
        ("EXPLAIN (ANALYZE, BUFFERS on) DELETE FROM t", "DELETE FROM t"),
        ("EXPLAIN (\"analyze\") DELETE FROM t", "DELETE FROM t"),
        ("explain analyse verbose DELETE FROM t", "DELETE FROM t"),
        ("EXPLAIN (SELECT 1)", "(SELECT 1)"),
    ] {
        assert_eq!(plain(&Postgres::default(), text).as_deref(), Ok(expected), "{text}");
    }
    let generic = |text| Postgres::default().explainable(text).unwrap().generic;
    assert!(generic("EXPLAIN (GENERIC_PLAN) SELECT $1"));
    assert!(!generic("EXPLAIN (COSTS) SELECT 1"));
}

#[test]
fn every_statement_with_a_plan_has_one() {
    for text in [
        "SELECT a, count(*) FROM t WHERE b IN (1, 2) GROUP BY a",
        "TABLE t",
        "VALUES ROW(1)",
        "WITH x (a) AS (SELECT 1) SELECT * FROM x",
        "WITH x AS (SELECT 1) DELETE FROM t WHERE a IN (SELECT * FROM x)",
        "SELECT * FROM t FOR UPDATE",
        "UPDATE t SET a = upper(b)",
        "DELETE FROM t",
        "INSERT INTO shop.t (a, `b c`) VALUES (1, now()) ON DUPLICATE KEY UPDATE a = VALUES(a)",
        "INSERT IGNORE t (a) SELECT b FROM u",
        "INSERT INTO t () VALUES ()",
        "REPLACE t SET a = 1",
        "/*!50000 SELECT */ 1",
    ] {
        assert_eq!(plain(&MySql::default(), text).as_deref(), Ok(text), "{text}");
    }
    for text in [
        "SELECT a, count(*) FROM t GROUP BY a",
        "TABLE t",
        "VALUES (1), (2)",
        "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
        "SELECT * FROM t FOR UPDATE",
        "SELECT 1 INTO x",
        "UPDATE t SET (a, b) = (1, 2)",
        "DELETE FROM t",
        "INSERT INTO shop.\"t\" (a, b) VALUES (1, 2) ON CONFLICT (a) DO UPDATE SET (a, b) = (1, 2)",
        "MERGE INTO t USING u ON t.a = u.a WHEN NOT MATCHED THEN INSERT (a) VALUES (1)",
        "CREATE TABLE x (a) AS SELECT 1",
        "CREATE MATERIALIZED VIEW x AS SELECT 1",
        "DECLARE c CURSOR FOR SELECT 1",
    ] {
        assert_eq!(plain(&Postgres::default(), text).as_deref(), Ok(text), "{text}");
    }
}

#[test]
fn everything_else_is_never_sent() {
    let both = [
        "CALL p()",
        "DO 1",
        "GRANT ALL ON t TO u",
        "DROP TABLE t",
        "TRUNCATE t",
        "SET a = 1",
        "EXECUTE p",
        "PREPARE p AS SELECT 1",
        "ALTER TABLE t ADD a int",
        "SHOW x",
        "COMMIT",
        "",
        "EXPLAIN",
        "EXPLAIN EXPLAIN SELECT 1",
        "EXPLAIN ANALYZE CALL p()",
        "nonsense",
        "CREATE INDEX i ON t (a)",
        "LOCK TABLES t WRITE",
        "EXPLAIN EXECUTE p",
    ];
    for text in both {
        assert_eq!(plain(&MySql::default(), text), Err(WrongKind), "{text}");
        assert_eq!(plain(&Postgres::default(), text), Err(WrongKind), "{text}");
    }
    for text in [
        "CREATE TABLE x AS SELECT 1",
        "KILL 1",
        "LOAD DATA INFILE 'x' INTO TABLE t",
        "HANDLER t OPEN",
        "DESCRIBE t",
        "EXPLAIN FOR CONNECTION 5",
        "EXPLAIN FORMAT=JSON FOR SCHEMA a DELETE FROM t",
        "EXPLAIN FORMAT=JSON INTO @x SELECT 1",
        "/*!80000 ANALYZE */ DELETE FROM t",
        "/*! ANALYZE */ TABLE t",
    ] {
        assert_eq!(plain(&MySql::default(), text), Err(WrongKind), "{text}");
    }
    for text in [
        "COPY t TO '/tmp/x'",
        "REFRESH MATERIALIZED VIEW x",
        "VACUUM t",
        "DO $$ BEGIN END $$",
        "CREATE TABLE x (a int)",
        "CREATE FUNCTION f() RETURNS int LANGUAGE sql AS 'SELECT 1'",
        "ANALYZE t",
    ] {
        assert_eq!(plain(&Postgres::default(), text), Err(WrongKind), "{text}");
    }
    // What the server would see is not certain, or it is more than one thing.
    for text in [
        "SELECT 1; DELETE FROM t",
        "SELECT 1 /*! ; DELETE FROM t */",
        "EXPLAIN /*! ANALYZE */ DELETE FROM t",
        "/*!80000 EXPLAIN SELECT */ 1",
        "SELECT 1 /*!99999 INTO OUTFILE 'x' */",
        "SELECT 'open",
        "SELECT (1",
    ] {
        assert_eq!(plain(&MySql::default(), text), Err(Unclear), "{text}");
    }
    for text in ["SELECT 1; DELETE FROM t", "SELECT 'open", "SELECT (1", "SELECT $$ x"] {
        assert_eq!(plain(&Postgres::default(), text), Err(Unclear), "{text}");
    }
}

#[test]
fn what_could_run_while_planning_is_found() {
    for text in [
        "SELECT wipe()",
        "SELECT * FROM (SELECT shop.wipe() a) x",
        "SELECT `count`(1)",
        "SELECT @a := 1",
        "UPDATE t SET a = 1 WHERE b = (SELECT wipe(1))",
        "INSERT INTO t (a) VALUES (wipe())",
        "INSERT INTO t VALUES (wipe())",
        "INSERT INTO t SELECT wipe()",
        "EXPLAIN SELECT wipe()",
    ] {
        assert_eq!(plain(&MySql::default(), text), Err(NoPlan::MayRun), "{text}");
    }
    for text in [
        "SELECT wipe()",
        "SELECT nextval('s')",
        "INSERT INTO t (a) VALUES (wipe())",
        "UPDATE t SET a = set(1)",
        "CREATE TABLE x AS SELECT wipe()",
        "EXPLAIN (VERBOSE) DELETE FROM t WHERE a = wipe()",
    ] {
        assert_eq!(plain(&Postgres::default(), text), Err(NoPlan::MayRun), "{text}");
    }
}

#[test]
fn the_facts_are_those_of_the_statement_itself() {
    for language in [&MySql::default() as &dyn Language, &Postgres::default()] {
        let found = language.explainable("EXPLAIN ANALYZE DELETE FROM t").unwrap();
        assert_eq!(found.facts.kind, StatementKind::Write);
        assert!(found.facts.affects_every_row && !found.is_query);
        let found = language.explainable("EXPLAIN SELECT * FROM t").unwrap();
        assert_eq!(found.facts.kind, StatementKind::Read);
        assert!(found.is_query);
    }
    let found = MySql::default().explainable("DELETE FROM shop.`a``b` WHERE x = 'y'").unwrap();
    for name in ["shop", "a`b", "x"] {
        assert!(found.names.iter().any(|n| n == name), "{name}");
    }
    assert!(!format!("{found:?}").contains("shop"));
}
