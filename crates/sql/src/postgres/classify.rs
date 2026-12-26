//! What a statement does: reads, writes and everything the safety checks ask.
//!
//! Works from the words the server would see, not from a full parse. A read must
//! prove itself: anything not recognized is [`StatementKind::Unknown`]. What a
//! view, an operator or a cast calls cannot be seen in the text.

use super::{Postgres, lexer::Lexer, words};
use crate::{
    Explainable, NoPlan, RowLimit, StatementFacts, StatementKind, TokenKind,
    part::{Part, asks_row_count, columns_of_cte, names_access_mode},
};
use StatementKind::{Ddl, Read, Session, Unknown, Write};

pub(super) fn inspect(text: &str, dialect: &Postgres) -> StatementFacts {
    let (parts, doubtful) = parts(text, dialect);
    let mut statements =
        parts.split(|p| p.kind == TokenKind::Delimiter).filter(|statement| !statement.is_empty());
    let Some(first) = statements.next() else { return StatementFacts::default() };
    let mut facts = inspect_one(first);
    for other in statements {
        let other = inspect_one(other);
        facts.kind = Unknown;
        facts.changes_transaction_mode |= other.changes_transaction_mode;
        facts.affects_every_row |= other.affects_every_row;
        facts.row_limit = RowLimit::Own;
    }
    if doubtful && matches!(facts.kind, Read | Session) {
        facts.kind = Unknown;
    }
    if facts.kind == Unknown {
        facts.keeps_state = true;
        facts.changes_context = true;
    }
    let asks_row_count = asks_row_count(&parts);
    StatementFacts { holds_password: holds_password(&parts), asks_row_count, ..facts }
}

/// Finds the statement that an `EXPLAIN` of ours can take, and what the server
/// could run while it plans.
pub(super) fn explainable(text: &str, dialect: &Postgres) -> Result<Explainable, NoPlan> {
    let (parts, doubtful) = parts(text, dialect);
    if doubtful || parts.iter().any(|p| p.kind == TokenKind::Delimiter) {
        return Err(NoPlan::Unclear);
    }
    let mut own = &parts[..];
    let mut generic = false;
    if own.first().is_some_and(|p| p.is("EXPLAIN")) {
        let (options, explained) = own.split_at(explained_at(own).0);
        generic = options.iter().any(|p| p.is("GENERIC_PLAN"));
        own = explained;
    }
    let first = own.iter().find(|p| !p.is_symbol("(")).ok_or(NoPlan::WrongKind)?;
    let is_query = first.is_any(&["SELECT", "TABLE", "VALUES", "WITH"]);
    // `CREATE TABLE t AS SELECT …`
    let creates = first.is("CREATE")
        && own.get(1).is_some_and(|p| {
            let kinds = ["TABLE", "TEMP", "TEMPORARY", "LOCAL", "GLOBAL", "UNLOGGED"];
            p.is_any(&kinds) || p.is("MATERIALIZED")
        })
        && own.iter().any(|p| p.depth == 0 && p.is("AS"));
    if !(is_query || creates || first.is_any(&["INSERT", "UPDATE", "DELETE", "MERGE", "DECLARE"])) {
        return Err(NoPlan::WrongKind);
    }
    let start = if own.len() == parts.len() { 0 } else { own[0].start(text) };
    let effects = effects(own);
    Ok(Explainable {
        start,
        facts: inspect(&text[start..], dialect),
        is_query,
        generic,
        may_run: effects != Read,
        only_unknown: effects == Unknown,
        names: Vec::new(),
    })
}

/// The tokens that matter, and whether the server might see something else.
fn parts<'a>(text: &'a str, dialect: &Postgres) -> (Vec<Part<'a>>, bool) {
    let mut parts = Vec::<Part<'a>>::new();
    let mut doubtful = text.contains('\0');
    let mut depth = 0_usize;
    let mut adjacent = false;
    for token in Lexer::new(text, dialect) {
        doubtful |= !token.closed || token.kind == TokenKind::Unknown;
        if !token.is_trivia() {
            let piece = &text[token.span.range()];
            let is = |symbol| token.kind == TokenKind::Punctuation && piece == symbol;
            if is(")") {
                doubtful |= depth == 0;
                depth = depth.saturating_sub(1);
            }
            parts.push(Part { kind: token.kind, text: piece, depth, adjacent });
            depth += usize::from(is("("));
        }
        adjacent = !token.is_trivia();
    }
    (parts, doubtful || depth > 0)
}

/// Whether a statement names the password of an account: in `PASSWORD '…'`, in
/// the options of a user mapping, or in a connection string.
fn holds_password(parts: &[Part<'_>]) -> bool {
    let mut managing = false;
    let mut begins = true;
    parts.iter().enumerate().any(|(at, part)| {
        if std::mem::take(&mut begins) {
            managing = part.is_any(&["CREATE", "ALTER", "SET"]);
        }
        begins = part.kind == TokenKind::Delimiter;
        if part.kind == TokenKind::Text {
            let text = part.text.to_ascii_lowercase();
            let names = text
                .match_indices("password")
                .any(|(at, word)| text[at + word.len()..].trim_start().starts_with('='));
            return names || (text.contains("://") && text.contains('@'));
        }
        let name = part.text.trim_matches('"').to_ascii_lowercase();
        managing
            && matches!(part.kind, TokenKind::Word | TokenKind::QuotedName)
            && name.ends_with("password")
            && parts.get(at + 1).is_some_and(|p| p.kind == TokenKind::Text)
    })
}

fn of(kind: StatementKind) -> StatementFacts {
    StatementFacts { kind, ..StatementFacts::default() }
}

fn inspect_one(parts: &[Part<'_>]) -> StatementFacts {
    let Some(first) = parts.first() else { return of(Unknown) };
    let second = |words: &[&str]| parts.get(1).is_some_and(|p| p.is_any(words));
    let has = |words: &[&str]| parts.iter().any(|p| p.is_any(words));
    if first.is_symbol("(") {
        return query(parts);
    }
    if !first.is_unquoted() {
        return of(Unknown);
    }
    match first.text.to_ascii_uppercase().as_str() {
        "SELECT" | "TABLE" | "VALUES" | "WITH" => query(parts),
        "INSERT" | "UPDATE" | "DELETE" | "MERGE" => StatementFacts { kind: Write, ..query(parts) },
        // It can hold a statement that changes rows, and may run a program.
        "COPY" => StatementFacts { affects_every_row: changes_every_row(parts), ..of(Write) },
        "SHOW" => StatementFacts { row_limit: RowLimit::Applies, ..of(Read) },
        "EXPLAIN" => explain(parts),

        "CALL" | "DO" | "LOAD" | "LOCK" => StatementFacts { keeps_state: true, ..of(Write) },
        "VACUUM" | "ANALYZE" | "ANALYSE" | "REINDEX" | "CLUSTER" | "CHECKPOINT" | "REFRESH"
        | "NOTIFY" | "REPACK" => of(Write),

        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "GRANT" | "REVOKE" | "COMMENT" | "SECURITY"
        | "REASSIGN" | "IMPORT" => StatementFacts {
            keeps_state: has(&["TEMPORARY", "TEMP"]),
            changes_context: second(&["SCHEMA"]) || has(&["OWNED"]),
            ..of(Ddl)
        },

        // Another session may have prepared it.
        "COMMIT" | "ROLLBACK" if second(&["PREPARED"]) => of(Write),
        "PREPARE" if second(&["TRANSACTION"]) => of(Write),
        // It can also undo a SET.
        "COMMIT" | "END" | "ROLLBACK" | "ABORT" => {
            StatementFacts { changes_context: true, ..of(Session) }
        }
        "SAVEPOINT" | "RELEASE" => of(Session),
        "BEGIN" | "START" => {
            StatementFacts { changes_transaction_mode: names_access_mode(parts), ..of(Session) }
        }
        "DECLARE" => {
            let start = parts.iter().position(|p| p.is("FOR")).map_or(parts.len(), |at| at + 1);
            let kind = query(&parts[start..]).kind.max_with(Session);
            StatementFacts { keeps_state: true, ..of(kind) }
        }
        // What they run was checked when it was declared.
        "FETCH" | "MOVE" | "CLOSE" | "PREPARE" | "DEALLOCATE" | "LISTEN" | "UNLISTEN" => {
            StatementFacts { keeps_state: true, ..of(Session) }
        }
        "SET" | "RESET" | "DISCARD" => StatementFacts {
            keeps_state: true,
            changes_context: true,
            changes_transaction_mode: names_access_mode(parts)
                || parts.iter().any(is_access_setting)
                || (!first.is("SET") && second(&["ALL"])),
            ..of(Session)
        },
        // EXECUTE runs text we cannot see. The rest is newer than this code.
        _ => of(Unknown),
    }
}

/// `transaction_read_only`, `default_transaction_read_only`, or a name that may
/// hide one of them.
fn is_access_setting(part: &Part<'_>) -> bool {
    let name = part.text.to_ascii_lowercase();
    name.trim_matches(['"', '\'']).ends_with("transaction_read_only")
        || (part.kind == TokenKind::QuotedName && name.starts_with("u&"))
}

/// A query, which can still change rows, create a table or call a function.
fn query(parts: &[Part<'_>]) -> StatementFacts {
    let functions = effects(parts);
    let mut kind = functions;
    for (at, part) in parts.iter().enumerate() {
        let before = at.checked_sub(1).map(|at| &parts[at]);
        let next_is = |words: &[&str]| parts.get(at + 1).is_some_and(|n| n.is_any(words));
        let found = if part.is("INTO") {
            // SELECT … INTO creates a table.
            if before.is_some_and(|b| b.is_any(&["INSERT", "MERGE"])) { Write } else { Ddl }
        } else if (part.is("FOR") && next_is(&["UPDATE", "SHARE", "NO", "KEY"]))
            || starts_change(parts, at)
        {
            Write
        } else if before.is_some_and(|b| b.is_symbol("(") || b.is_symbol(")"))
            && part.is_any(&["ALTER", "CREATE", "DROP", "GRANT", "REVOKE", "TRUNCATE"])
            && parts.get(at + 1).is_some_and(Part::is_unquoted)
        {
            Unknown // not valid here
        } else {
            Read
        };
        kind = kind.max_with(found);
    }
    let start = parts.iter().position(|p| !p.is_symbol("(")).unwrap_or(0);
    let depth = parts.get(start).map_or(0, |p| p.depth);
    let limited = parts.iter().any(|p| p.depth == depth && p.is_any(&["LIMIT", "FETCH"]));
    // Only names of settings appear as text here.
    let sets = |p: &Part<'_>| {
        p.kind != TokenKind::Text && p.text.trim_matches('"').eq_ignore_ascii_case("set_config")
    };
    let returns_changes = (0..parts.len()).any(|at| starts_change(parts, at));
    StatementFacts {
        kind,
        affects_every_row: changes_every_row(parts),
        row_limit: if limited || returns_changes { RowLimit::Own } else { RowLimit::Applies },
        keeps_state: functions != Read
            || (kind == Ddl && parts.iter().any(|p| p.is_any(&["TEMP", "TEMPORARY"]))),
        changes_context: functions != Read,
        changes_transaction_mode: parts.iter().any(sets),
        holds_password: false,
        asks_row_count: false,
    }
}

/// Whether an `INSERT`, `UPDATE`, `DELETE` or `MERGE` starts here. None of the
/// words is reserved, so each can also be a name.
fn starts_change(parts: &[Part<'_>], at: usize) -> bool {
    let part = &parts[at];
    let next = parts.get(at + 1);
    let fits = if part.is("DELETE") {
        next.is_some_and(|n| n.is("FROM"))
    } else if part.is_any(&["INSERT", "MERGE"]) {
        next.is_some_and(|n| n.is("INTO"))
    } else {
        part.is("UPDATE")
            && next.is_some_and(|n| {
                matches!(n.kind, TokenKind::Word | TokenKind::QuotedName) || n.is("ONLY")
            })
    };
    fits && at.checked_sub(1).is_none_or(|before| {
        let before = &parts[before];
        // After its CTEs, which can end with a name.
        before.is_symbol("(")
            || before.is_symbol(")")
            || before.kind == TokenKind::QuotedName
            // Not `ON CONFLICT DO UPDATE` or `FOR NO KEY UPDATE`.
            || (before.kind == TokenKind::Word && !before.is_any(&["KEY"]))
    })
}

/// Whether an `UPDATE` or `DELETE` anywhere in it has no condition.
fn changes_every_row(parts: &[Part<'_>]) -> bool {
    parts.iter().enumerate().any(|(at, part)| {
        part.is_any(&["UPDATE", "DELETE"])
            && starts_change(parts, at)
            && !parts[at + 1..]
                .iter()
                .take_while(|p| p.depth >= part.depth)
                .any(|p| p.depth == part.depth && p.is("WHERE"))
    })
}

/// What the functions in a statement do.
fn effects(parts: &[Part<'_>]) -> StatementKind {
    let mut kind = Read;
    for at in 1..parts.len() {
        if !parts[at].is_symbol("(") {
            continue;
        }
        let name = &parts[at - 1];
        let quoted = name.kind == TokenKind::QuotedName;
        if !quoted && name.kind != TokenKind::Word {
            continue; // every reserved word that is a function only computes
        }
        let before = at.checked_sub(2).map(|i| &parts[i]);
        let after = |symbol| before.is_some_and(|b| b.is_symbol(symbol));
        let after_word = |words: &[&str]| before.is_some_and(|b| b.is_any(words));
        // `WITH x (a) AS (…)`, `AS x (a)`, `(…) x (a)` and `CAST(a AS x(1))`.
        let is_alias = after_word(&["AS", "WITH", "RECURSIVE"])
            || (after(")") && belongs_to_parentheses(parts, at - 1))
            || after("::")
            // `FROM t, f(1) AS (a int)` looks the same.
            || (after(",")
                && columns_of_cte(&parts[at..])
                && clause(parts, at - 1).is_some_and(|word| word.is("WITH")));
        let built_in = after(".")
            && at >= 3
            && parts[at - 3].is("PG_CATALOG")
            && !at.checked_sub(4).is_some_and(|i| parts[i].is_symbol("."));
        let grammar = !quoted
            && !after(".")
            && (words::is_column_keyword(name.text)
                || name.is_any(&["CUBE", "ROLLUP"])
                || (name.is("BY") && after_word(&["PARTITION"]))
                || (name.is("SETS") && after_word(&["GROUPING"]))
                || (name.is("MATERIALIZED") && after_word(&["AS", "NOT"]))
                || (name.is("CONFLICT") && after_word(&["ON"]))
                || (name.is("INSERT") && after_word(&["THEN"]))
                // `UPDATE t SET (a, b) = …`
                || (name.is("SET")
                    && (after_word(&["UPDATE"])
                        || before.is_some_and(|b| {
                            matches!(b.kind, TokenKind::Word | TokenKind::QuotedName)
                        }))));
        if is_alias || grammar || changed_columns(parts, at) {
            continue;
        }
        let known = !quoted && (built_in || !after("."));
        let found = if known && words::only_reads(name.text) {
            Read
        } else if known && name.is_any(&["NEXTVAL", "SETVAL"]) {
            Write
        } else {
            Unknown
        };
        kind = kind.max_with(found);
    }
    kind
}

/// Whether a name after a `)` belongs to what stands before it: as the alias of
/// something in a `FROM`, or as the `OVER` or `FILTER` of a function. After
/// `DISTINCT ON (…)` and `OPERATOR(…)` it begins something new, such as a call.
fn belongs_to_parentheses(parts: &[Part<'_>], name: usize) -> bool {
    let depth = parts[name].depth;
    let open = parts[..name - 1].iter().rposition(|p| p.is_symbol("(") && p.depth == depth);
    let owner = open.and_then(|open| open.checked_sub(1)).map(|at| &parts[at]);
    if owner.is_some_and(|p| p.is_any(&["ON", "OPERATOR"])) {
        return false;
    }
    parts[name].is_any(&["OVER", "FILTER"])
        || clause(parts, name).is_some_and(|word| word.is_any(&["FROM", "JOIN", "INTO"]))
}

/// The word that begins the clause around a token, also from outside its
/// parentheses.
fn clause<'p, 'a>(parts: &'p [Part<'a>], at: usize) -> Option<&'p Part<'a>> {
    let words = ["SELECT", "FROM", "JOIN", "WHERE", "HAVING", "INTO", "RETURNING", "WITH"];
    let mut depth = parts[at].depth;
    (0..at).rev().find_map(|at| {
        let part = &parts[at];
        if part.depth > depth {
            return None;
        }
        depth = part.depth;
        let next_is = |words| parts.get(at + 1).is_some_and(|next| next.is_any(words));
        // `IS DISTINCT FROM`, `WITH ORDINALITY` and `timestamp WITH time zone`.
        let other = (part.is("FROM") && at > 0 && parts[at - 1].is("DISTINCT"))
            || (part.is("WITH") && next_is(&["ORDINALITY", "TIME"]));
        (part.is_any(&words) && !other).then_some(part)
    })
}

/// `INSERT INTO a.t (…)` and `CREATE TABLE t (…) AS`, whose parentheses hold columns.
fn changed_columns(parts: &[Part<'_>], open: usize) -> bool {
    let named = |p: &&Part<'_>| {
        matches!(p.kind, TokenKind::Word | TokenKind::QuotedName) || p.is_symbol(".")
    };
    parts[..open].iter().rev().find(|p| !named(p)).is_some_and(|p| p.is_any(&["INTO", "TABLE"]))
}

/// Where the statement after `EXPLAIN` and its options begins, and whether the
/// options make the server run it.
fn explained_at(parts: &[Part<'_>]) -> (usize, bool) {
    let mut start = 1;
    let mut runs = false;
    // `EXPLAIN (ANALYZE, BUFFERS) …`, but not `EXPLAIN (SELECT …)`.
    let listed = parts.get(1).is_some_and(|p| p.is_symbol("("))
        && parts.get(2).is_some_and(|p| {
            !p.is_symbol("(") && !p.is_any(&["SELECT", "WITH", "VALUES", "TABLE"])
        });
    if listed {
        let close = parts[2..].iter().position(|p| p.is_symbol(")") && p.depth == parts[1].depth);
        start = close.map_or(parts.len(), |close| close + 3);
        // Whatever its value: `ANALYZE off` is rare.
        runs = parts[2..start]
            .iter()
            .any(|p| p.is_any(&["ANALYZE", "ANALYSE"]) || p.kind == TokenKind::QuotedName);
    }
    while let Some(part) = parts.get(start).filter(|p| p.is_any(&["ANALYZE", "ANALYSE", "VERBOSE"]))
    {
        runs |= !part.is("VERBOSE");
        start += 1;
    }
    (start, runs)
}

fn explain(parts: &[Part<'_>]) -> StatementFacts {
    let (start, runs) = explained_at(parts);
    let explained = &parts[start..];
    if runs {
        return StatementFacts { row_limit: RowLimit::Own, ..inspect_one(explained) };
    }
    // Planning calls some functions, and EXECUTE names a text we cannot see.
    let hidden = explained.first().is_none_or(|p| p.is("EXECUTE"));
    of(if hidden || effects(explained) != Read { Unknown } else { Read })
}
