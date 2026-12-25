//! Which keywords and snippets fit at each place, best first.

use super::super::parser::{BlockKind, Clause};

pub(super) const STATEMENTS: &[&str] = &[
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "WITH",
    "REPLACE",
    "CREATE",
    "ALTER",
    "DROP",
    "TRUNCATE",
    "SHOW",
    "DESCRIBE",
    "EXPLAIN",
    "USE",
    "SET",
    "CALL",
    "BEGIN",
    "START TRANSACTION",
    "COMMIT",
    "ROLLBACK",
    "SAVEPOINT",
    "RENAME",
    "ANALYZE",
    "OPTIMIZE",
    "KILL",
    "GRANT",
    "REVOKE",
];

/// What the popup shows, and the text to insert, where `|` is the cursor.
pub(super) const SNIPPETS: &[(&str, &str)] = &[
    ("SELECT * FROM …", "SELECT * FROM |"),
    ("SELECT … FROM … WHERE …", "SELECT | FROM  WHERE "),
    ("SELECT COUNT(*) FROM …", "SELECT COUNT(*) FROM |"),
    ("INSERT INTO … VALUES …", "INSERT INTO | () VALUES ()"),
    ("UPDATE … SET … WHERE …", "UPDATE | SET  WHERE "),
    ("DELETE FROM … WHERE …", "DELETE FROM | WHERE "),
    ("WITH … AS …", "WITH | AS (\n  \n)\nSELECT * FROM "),
    ("CREATE TABLE …", "CREATE TABLE | (\n  id BIGINT PRIMARY KEY AUTO_INCREMENT\n)"),
];

pub(super) const QUERY_START: &[&str] = &["SELECT", "WITH", "TABLE", "VALUES"];
pub(super) const MAIN_STATEMENT: &[&str] = &["SELECT", "UPDATE", "DELETE", "TABLE"];
pub(super) const INSERT_SOURCE: &[&str] = &["VALUES", "SELECT", "SET", "WITH", "TABLE"];

const SET_OPERATORS: &[&str] = &["UNION", "UNION ALL", "INTERSECT", "EXCEPT"];
const LOCKS: &[&str] = &["FOR UPDATE", "FOR SHARE"];
const JOINS: &[&str] = &[
    "JOIN",
    "LEFT JOIN",
    "RIGHT JOIN",
    "INNER JOIN",
    "CROSS JOIN",
    "NATURAL JOIN",
    "STRAIGHT_JOIN",
];
const OPERATORS: &[&str] = &[
    "AND",
    "OR",
    "IS NULL",
    "IS NOT NULL",
    "IN",
    "NOT IN",
    "LIKE",
    "NOT LIKE",
    "BETWEEN",
    "NOT BETWEEN",
    "REGEXP",
    "XOR",
    "DIV",
    "MOD",
    "COLLATE",
];

/// Where a value can stand.
pub(super) fn before_value(clause: Clause, first: bool, or_query: bool) -> Vec<&'static str> {
    let mut words = Vec::new();
    if or_query {
        words.push("SELECT");
    }
    match clause {
        Clause::Limit => return words,
        Clause::Select if first => words.push("DISTINCT"),
        Clause::Set | Clause::Values => words.push("DEFAULT"),
        _ => {}
    }
    words.extend(["NOT", "EXISTS", "CASE", "NULL", "TRUE", "FALSE", "INTERVAL", "BINARY"]);
    words
}

/// After a value: what continues it, then what can follow its clause.
pub(super) fn after_value(clause: Clause, block: Option<BlockKind>) -> Vec<&'static str> {
    let mut words = Vec::new();
    match clause {
        Clause::OrderBy => words.extend(["ASC", "DESC"]),
        Clause::Limit => {}
        Clause::Select => words.push("AS"),
        _ => {}
    }
    if clause != Clause::Limit {
        words.extend(OPERATORS);
        words.extend(["WHEN", "THEN", "ELSE", "END"]);
    }
    words.extend(after_clause(clause, block));
    words
}

/// What can follow a finished clause.
pub(super) fn after_clause(clause: Clause, block: Option<BlockKind>) -> Vec<&'static str> {
    let changes = matches!(block, Some(BlockKind::Update | BlockKind::Delete));
    let mut words: Vec<&str> = Vec::new();
    if matches!(clause, Clause::From | Clause::On { .. }) {
        words.extend(JOINS);
        if block == Some(BlockKind::Update) {
            words.push("SET");
        }
    }
    let rest: &[&str] = match clause {
        Clause::Select => &["FROM", "WHERE", "GROUP BY", "HAVING", "ORDER BY", "LIMIT"],
        Clause::From | Clause::On { .. } | Clause::Set => {
            &["WHERE", "GROUP BY", "HAVING", "WINDOW", "ORDER BY", "LIMIT"]
        }
        Clause::Where => &["GROUP BY", "HAVING", "WINDOW", "ORDER BY", "LIMIT"],
        Clause::GroupBy => &["WITH ROLLUP", "HAVING", "WINDOW", "ORDER BY", "LIMIT"],
        Clause::Having => &["WINDOW", "ORDER BY", "LIMIT"],
        Clause::Window => &["ORDER BY", "LIMIT"],
        Clause::OrderBy => &["LIMIT"],
        Clause::Limit => &["OFFSET"],
        Clause::Values => return vec!["ON DUPLICATE KEY UPDATE"],
        Clause::Other => return words,
    };
    let select_only = ["GROUP BY", "HAVING", "WINDOW", "WITH ROLLUP", "OFFSET"];
    words.extend(rest.iter().filter(|w| !(changes && select_only.contains(w))));
    if !changes && block != Some(BlockKind::Insert) {
        if !matches!(clause, Clause::OrderBy | Clause::Limit) {
            words.extend(SET_OPERATORS);
        }
        if clause != Clause::Select {
            words.extend(LOCKS);
        }
    }
    words
}

pub(super) fn after_table(
    aliased: bool,
    awaits_condition: bool,
    block: Option<BlockKind>,
) -> Vec<&'static str> {
    let mut words = Vec::new();
    if awaits_condition {
        words.extend(["ON", "USING"]);
    }
    if block == Some(BlockKind::Update) {
        words.push("SET");
    }
    for word in after_clause(Clause::From, block) {
        if !words.contains(&word) {
            words.push(word);
        }
    }
    if !aliased {
        words.push("AS");
    }
    words.extend(["USE INDEX", "FORCE INDEX", "IGNORE INDEX", "PARTITION"]);
    words
}

pub(super) fn after_query() -> Vec<&'static str> {
    let mut words = SET_OPERATORS.to_vec();
    words.extend(["ORDER BY", "LIMIT"]);
    words
}

/// Where the parser cannot tell what fits, and in a statement too large to parse.
pub(super) const ANYWHERE: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "JOIN",
    "LEFT JOIN",
    "ON",
    "GROUP BY",
    "HAVING",
    "ORDER BY",
    "LIMIT",
    "INSERT",
    "INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE",
    "AND",
    "OR",
    "NOT",
    "NULL",
    "NOT NULL",
    "IS",
    "IN",
    "EXISTS",
    "LIKE",
    "BETWEEN",
    "AS",
    "DISTINCT",
    "UNION",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "TABLE",
    "VIEW",
    "INDEX",
    "UNIQUE",
    "PRIMARY KEY",
    "FOREIGN KEY",
    "REFERENCES",
    "CONSTRAINT",
    "KEY",
    "COLUMN",
    "ADD",
    "MODIFY",
    "CHANGE",
    "DROP",
    "RENAME",
    "TO",
    "DEFAULT",
    "AUTO_INCREMENT",
    "COMMENT",
    "ENGINE",
    "CASCADE",
    "IF",
    "PROCEDURE",
    "FUNCTION",
    "TRIGGER",
    "DATABASE",
    "SCHEMA",
    "TEMPORARY",
    "ROW",
    "ROLLUP",
    "ROLLBACK",
    "INT",
    "BIGINT",
    "TINYINT",
    "SMALLINT",
    "DECIMAL",
    "DOUBLE",
    "FLOAT",
    "CHAR",
    "VARCHAR",
    "TEXT",
    "LONGTEXT",
    "BLOB",
    "VARBINARY",
    "JSON",
    "ENUM",
    "DATE",
    "DATETIME",
    "TIME",
    "TIMESTAMP",
    "YEAR",
    "DAY",
    "HOUR",
    "MINUTE",
    "MONTH",
    "SECOND",
    "WEEK",
    "QUARTER",
    "MICROSECOND",
    "UNSIGNED",
    "SIGNED",
    "TABLES",
    "COLUMNS",
    "DATABASES",
    "PROCESSLIST",
    "STATUS",
    "VARIABLES",
    "WARNINGS",
    "GLOBAL",
    "SESSION",
    "ANALYZE",
    "FORMAT",
];
