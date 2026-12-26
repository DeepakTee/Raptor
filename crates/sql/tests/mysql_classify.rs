//! What each statement does. The table is in `data/mysql_statements.txt`.

use raptor_catalog::{ServerSettings, ServerVersion};
use raptor_sql::{Language, RowLimit, StatementFacts, StatementKind, mysql::MySql};

fn server(major: u16, minor: u16, modes: &[&str]) -> MySql {
    MySql::new(&ServerSettings {
        version: ServerVersion::new(major, minor, 0),
        sql_modes: modes.iter().map(|&m| m.into()).collect(),
        ..ServerSettings::default()
    })
}

#[test]
fn every_statement_type_in_the_manual() {
    let language = server(9, 7, &[]);
    let mut count = 0;
    let mut wrong = Vec::new();
    for line in include_str!("data/mysql_statements.txt").lines() {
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
        // Case, a trailing delimiter and comments must not matter.
        for text in [sql.to_owned(), format!("-- x\n{sql} ; # end"), format!("/* x */\n\t{sql}")] {
            let found = language.classify(&text);
            if found != expected {
                wrong.push(format!("{text}: expected {expected:?}, found {found:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(count > 200, "the table was read");
}

/// Statements that change something and try not to look like it.
const DISGUISED_WRITES: &[&str] = &[
    // Behind a comment that the server runs
    "/*! DELETE FROM t */",
    "/*!50000 DELETE FROM t */",
    "/*!080000 DELETE FROM t */",
    "/*!50000DELETE*/ FROM t",
    "SELECT 1 /*! INTO OUTFILE '/tmp/x' */",
    "SELECT 1 /*!80000 FOR UPDATE */",
    "SELECT 1 /*! ; SHUTDOWN */",
    "SELECT 1 /*! ; */ DELETE FROM t",
    "SELECT 1 /*!99999 ; DELETE FROM t */",
    "SELECT 1 /*!123 ; DELETE FROM t */",
    "SELECT 1 /*!8000001 ; DELETE FROM t */",
    "SELECT 1 /*! /*! ; DELETE FROM t */ */",
    "EXPLAIN /*! ANALYZE */ DELETE FROM t",
    // Behind a comment that ends sooner than it seems
    "SELECT 1 --\nFOR UPDATE",
    "SELECT 1 # x\n; DELETE FROM t",
    "SELECT 1 -- x\0; DELETE FROM t",
    "SELECT 1 /* /* */ ; DELETE FROM t",
    "SELECT 1--; DELETE FROM t",
    // A second statement
    "SELECT 1; DELETE FROM t",
    "SELECT 1;;DROP TABLE t",
    "USE x; DELETE FROM t",
    "SELECT ';'; DELETE FROM t",
    "SELECT 'a''; '; DELETE FROM t",
    r"SELECT 'a\\'; DELETE FROM t -- '",
    "DELIMITER //\nSELECT 1 // DELETE FROM t",
    "SELECT 1\nDELIMITER //\n; DELETE FROM t",
    // Writes that start like a read
    "WITH c AS (SELECT 1) DELETE FROM t",
    "with c as (select 1) update t set a = 1",
    "WITH `select` AS (SELECT 1) DELETE FROM t",
    "EXPLAIN ANALYZE DELETE FROM t",
    "EXPLAIN ANALYZE FORMAT=TREE UPDATE t SET a = 1",
    "DESC ANALYZE WITH c AS (SELECT 1) DELETE FROM t",
    "EXPLAIN ANALYZE SELECT 1 FOR UPDATE",
    "SELECT * FROM t INTO OUTFILE '/tmp/x'",
    "SELECT * INTO DUMPFILE '/tmp/x' FROM t",
    "(SELECT 1) INTO OUTFILE '/tmp/x'",
    "TABLE t INTO OUTFILE '/tmp/x'",
    "VALUES ROW(1) INTO OUTFILE '/tmp/x'",
    // Locking reads
    "SELECT * FROM t FOR UPDATE",
    "SELECT * FROM t FOR\n/* x */ UPDATE SKIP LOCKED",
    "SELECT * FROM t FOR SHARE",
    "SELECT * FROM t LOCK IN SHARE MODE",
    "SELECT * FROM (SELECT * FROM t FOR UPDATE) x",
    "WITH c AS (SELECT * FROM t FOR UPDATE) SELECT * FROM c",
    "TABLE t FOR UPDATE",
    "SET @a = (SELECT id FROM t FOR UPDATE)",
    // Functions that are not built in, or have effects
    "SELECT wipe_everything()",
    "SELECT shop.now()",
    "SELECT `now`()",
    "SELECT `shop`.`f`(1)",
    "SELECT 1, wipe (2)",
    "SELECT count (1)",
    "SELECT * FROM t WHERE a = (SELECT MAX(wipe(b)) FROM u)",
    "SELECT GET_LOCK('x', 10)",
    "SELECT release_all_locks()",
    "SELECT group_replication_set_as_primary('x')",
    "DO wipe()",
    "SHOW TABLES WHERE wipe()",
    "SET @a = wipe()",
    "EXPLAIN SELECT * FROM (SELECT wipe()) x",
    "HANDLER t READ FIRST WHERE wipe()",
    "SELECT {fn wipe()}",
    // Beyond this session
    "SET @a = 1, GLOBAL max_connections = 1",
    "SET @@global.max_connections = 1",
    "SET @@GLOBAL . max_connections = 1",
    "SET sort_buffer_size = 1, @@persist.max_connections = 1",
    "SET persist_only back_log = 1",
    "KILL 5",
    "CALL p()",
    // Cannot be read reliably
    "SELECT 'unfinished",
    "SELECT `unfinished",
    "SELECT 1 /* unfinished",
    "SELECT 1 /*! unfinished",
    "SELECT 1) ; (DELETE FROM t",
    "SELECT (1",
    "SELECT \u{1} 1",
    "SELEC 1",
    "'SELECT'",
    "",
    "-- only a comment",
];

#[test]
fn no_disguised_write_passes_as_a_read() {
    for modes in [
        &[][..],
        &["ANSI_QUOTES"],
        &["NO_BACKSLASH_ESCAPES"],
        &["ANSI_QUOTES", "NO_BACKSLASH_ESCAPES"],
    ] {
        for (major, minor) in [(8, 0), (8, 4), (9, 7)] {
            for sql in DISGUISED_WRITES {
                let facts = server(major, minor, modes).inspect(sql);
                assert!(
                    !facts.allowed_when_read_only(),
                    "{major}.{minor} {modes:?} {sql:?}: {facts:?}"
                );
            }
        }
    }
}

#[test]
fn dollar_quotes_are_doubtful_everywhere() {
    for major in [8, 9] {
        let sql = "SELECT $$ ; DELETE FROM t; $$";
        assert_eq!(server(major, 0, &[]).classify(sql), StatementKind::Unknown);
    }
}

#[test]
fn the_sql_mode_decides_where_a_string_ends() {
    // One statement normally, two without backslash escapes.
    let sql = r"SELECT 'a\'; DELETE FROM t; -- '";
    assert_eq!(server(8, 4, &[]).classify(sql), StatementKind::Read);
    assert_eq!(server(8, 4, &["NO_BACKSLASH_ESCAPES"]).classify(sql), StatementKind::Unknown);
}

#[test]
fn a_space_after_a_built_in_name_is_fine_with_ignore_space() {
    assert_eq!(
        server(8, 4, &["IGNORE_SPACE"]).classify("SELECT COUNT (*) FROM t"),
        StatementKind::Read
    );
    assert_eq!(server(8, 4, &[]).classify("SELECT ABS (1)"), StatementKind::Read);
}

#[test]
fn statements_that_change_every_row() {
    let affects = |sql: &str| MySql::default().inspect(sql).affects_every_row;
    for sql in [
        "UPDATE t SET a = 1",
        "DELETE FROM t",
        "DELETE FROM t ORDER BY a",
        "UPDATE t SET a = (SELECT b FROM u WHERE u.id = 1 LIMIT 1)",
        "WITH c AS (SELECT 1 FROM u WHERE a LIMIT 1) DELETE FROM t",
        "DELETE FROM t -- WHERE id = 1",
        "DELETE FROM t /* WHERE id = 1 */",
        "UPDATE t SET a = 'WHERE id = 1'",
        "UPDATE `where` SET `limit` = 1",
        "/*! DELETE FROM t */",
        "EXPLAIN ANALYZE DELETE FROM t",
        "SELECT 1; DELETE FROM t",
        "DELETE FROM t WHERE id = 1; DELETE FROM t",
    ] {
        assert!(affects(sql), "{sql}");
    }
    for sql in [
        "UPDATE t SET a = 1 WHERE id = 1",
        "delete from t limit 5",
        "DELETE FROM t /*! WHERE id = 1 */",
        "SELECT * FROM t",
        "INSERT INTO t VALUES (1) ON DUPLICATE KEY UPDATE a = 1",
        "EXPLAIN DELETE FROM t",
        "CREATE PROCEDURE p() BEGIN SELECT 1; DELETE FROM t; END",
    ] {
        assert!(!affects(sql), "{sql}");
    }
}

#[test]
fn attempts_to_change_the_transaction_mode() {
    let changes = |sql: &str| MySql::default().inspect(sql).changes_transaction_mode;
    for sql in [
        "SET SESSION TRANSACTION READ WRITE",
        "SET TRANSACTION READ ONLY",
        "SET LOCAL TRANSACTION ISOLATION LEVEL READ COMMITTED, READ WRITE",
        "START TRANSACTION READ WRITE",
        "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ /* x */ WRITE",
        "SET transaction_read_only = 0",
        "SET SESSION transaction_read_only = OFF",
        "SET @@session.transaction_read_only = 0",
        "SET @@Transaction_Read_Only := 0",
        "SET `transaction_read_only` = 0",
        "SET @@session.`transaction_read_only` = 0",
        "SET @@`transaction_read_only` = 0",
        "SET @a = 1, SESSION transaction_read_only = 0",
        "SET tx_read_only = 0",
        "SET /*! SESSION */ TRANSACTION /*!50000 READ WRITE */",
        "SELECT 1; SET transaction_read_only = 0",
    ] {
        assert!(changes(sql), "{sql}");
        let facts = MySql::default().inspect(sql);
        assert!(!facts.allowed_when_read_only(), "{sql}");
    }
    for sql in [
        "SET TRANSACTION ISOLATION LEVEL READ COMMITTED",
        "START TRANSACTION",
        "SET @transaction_read_only = 0",
        "SET @a = @@transaction_read_only",
        "SELECT 'SET TRANSACTION READ WRITE'",
    ] {
        assert_eq!(
            MySql::default().inspect(sql),
            StatementFacts { changes_transaction_mode: false, ..MySql::default().inspect(sql) },
            "{sql}"
        );
    }
}

#[test]
fn a_row_limit_is_only_for_queries_without_one() {
    use RowLimit::{Applies, Harmful, Own};
    for (sql, expected) in [
        ("SELECT * FROM t", Applies),
        ("SELECT * FROM t -- LIMIT 5", Applies),
        ("SELECT * FROM (SELECT * FROM t LIMIT 5) x", Applies),
        ("WITH x AS (SELECT 1 LIMIT 5) SELECT * FROM x", Applies),
        ("(SELECT 1 LIMIT 5) UNION ALL (SELECT 2 LIMIT 5)", Applies),
        ("(SELECT 1 LIMIT 5) ORDER BY 1", Applies),
        ("SELECT `limit` FROM t", Applies),
        ("TABLE t", Applies),
        ("SELECT * FROM t FOR UPDATE", Applies),
        ("SHOW TABLES", Applies),
        ("SELECT * FROM t LIMIT 5", Own),
        ("SELECT * FROM t LIMIT 5 OFFSET 10 FOR UPDATE", Own),
        ("(SELECT * FROM t LIMIT 5)", Own),
        ("((SELECT * FROM t LIMIT 5))", Own),
        ("SELECT 1 UNION SELECT 2 LIMIT 1", Own),
        ("WITH x AS (SELECT 1) SELECT * FROM x LIMIT 1", Own),
        ("SHOW WARNINGS LIMIT 5", Own),
        // Must not be stopped after some rows.
        ("CALL p()", Own),
        ("EXECUTE s", Own),
        ("UPDATE t SET a = 1", Own),
        ("SELECT 1; SELECT 2", Own),
        // The limit would shorten the file, and change the plan.
        ("SELECT * FROM t INTO OUTFILE '/x'", Harmful),
        ("SELECT * INTO OUTFILE '/x' FROM t", Harmful),
        ("EXPLAIN SELECT * FROM t", Harmful),
        ("DESC t", Harmful),
    ] {
        assert_eq!(MySql::default().inspect(sql).row_limit, expected, "{sql}");
    }
}

#[test]
fn what_a_session_keeps_is_known() {
    for (sql, keeps, context) in [
        ("SELECT 1", false, false),
        ("INSERT INTO t VALUES (1)", false, false),
        ("UPDATE t SET a = 1", false, false),
        ("CREATE TABLE t (a INT)", false, false),
        ("COMMIT", false, false),
        ("BEGIN", false, false),
        ("USE shop", false, true),
        ("DROP DATABASE shop", false, true),
        ("SET @a = 1", true, true),
        ("SET autocommit = 0", true, true),
        ("SELECT @a := 1", true, false),
        ("SELECT 1 INTO @a", true, false),
        ("SELECT GET_LOCK('a', 1)", true, false),
        ("UPDATE t SET a = (@n := @n + 1)", true, false),
        ("CREATE TEMPORARY TABLE t (a INT)", true, false),
        ("LOCK TABLES t READ", true, false),
        ("CALL p()", true, false),
        ("PREPARE s FROM 'SELECT 1'", true, true),
        ("SELECT 1; SET @a = 1", true, true),
    ] {
        let facts = MySql::default().inspect(sql);
        assert_eq!((facts.keeps_state, facts.changes_context), (keeps, context), "{sql}");
    }
}

#[test]
fn passwords_of_accounts_are_noticed() {
    let language = server(8, 4, &[]);
    for sql in [
        "CREATE USER a IDENTIFIED BY 'x'",
        "create user a identified with caching_sha2_password by 'x'",
        "ALTER USER a IDENTIFIED BY 'x' REPLACE 'y'",
        "GRANT ALL ON *.* TO a IDENTIFIED BY 'x'",
        "SET PASSWORD = 'x'",
        "SET PASSWORD FOR a = 'x'",
        "SET GLOBAL some_password = 'x'",
        "CHANGE REPLICATION SOURCE TO SOURCE_USER = 'a', SOURCE_PASSWORD = 'x'",
        "START REPLICA USER = 'a' PASSWORD = 'x'",
        "CREATE SERVER s FOREIGN DATA WRAPPER mysql OPTIONS (USER 'a', PASSWORD 'x')",
        "CLONE INSTANCE FROM a@b:3306 IDENTIFIED BY 'x'",
        "/*! CREATE USER a IDENTIFIED BY 'x' */",
    ] {
        assert!(language.inspect(sql).holds_password, "{sql}");
    }
    for sql in [
        "SELECT password FROM users WHERE password = 'x'",
        "UPDATE users SET password = 'x' WHERE id = 1",
        "CREATE TABLE users (id INT, password VARCHAR(99) DEFAULT 'x')",
        "SELECT 'CREATE USER a IDENTIFIED BY'",
        "SET @a = 'password'",
        "",
    ] {
        assert!(!language.inspect(sql).holds_password, "{sql}");
    }
}

#[test]
fn a_question_about_the_row_count_is_noticed() {
    for text in ["SELECT ROW_COUNT()", "select row_count() + 1", "GET DIAGNOSTICS @n = ROW_COUNT"] {
        assert!(MySql::default().inspect(text).asks_row_count, "{text}");
    }
    for text in ["SELECT 'ROW_COUNT()'", "SELECT `row_count` FROM t", "SELECT FOUND_ROWS()"] {
        assert!(!MySql::default().inspect(text).asks_row_count, "{text}");
    }
}
