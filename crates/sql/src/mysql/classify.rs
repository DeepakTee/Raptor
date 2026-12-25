//! What a statement does: reads, writes and everything the safety checks ask.
//!
//! Works from the words the server would see, not from a full parse. A read must
//! prove itself: anything not recognized is [`StatementKind::Unknown`].

use super::{
    MySql,
    lexer::Lexer,
    words::{FunctionEffect, function_effect, is_grammar_word, needs_adjacent_parenthesis},
};
use crate::{RowLimit, StatementFacts, StatementKind, TokenKind};
use StatementKind::{Ddl, Read, Session, Unknown, Write};

/// A token that is not trivia.
#[derive(Clone, Copy)]
struct Part<'a> {
    kind: TokenKind,
    text: &'a str,
    /// How many parentheses are open around it. Both of a pair have the depth
    /// outside.
    depth: usize,
    /// It touches the token before it.
    adjacent: bool,
}

impl Part<'_> {
    /// Whether it is this keyword, given in upper case.
    fn is(&self, word: &str) -> bool {
        matches!(self.kind, TokenKind::ReservedWord | TokenKind::Word)
            && self.text.eq_ignore_ascii_case(word)
    }

    fn is_any(&self, words: &[&str]) -> bool {
        words.iter().any(|word| self.is(word))
    }

    fn is_symbol(&self, symbol: &str) -> bool {
        matches!(self.kind, TokenKind::Punctuation | TokenKind::Operator) && self.text == symbol
    }
}

pub(super) fn inspect(text: &str, dialect: &MySql) -> StatementFacts {
    let (parts, doubtful) = parts(text, dialect);
    let holds_password = holds_password(&parts);
    let mut statements = parts // The lexer does not end a statement inside an executable comment, but the
        // server does.
        .split(|p| p.kind == TokenKind::Delimiter || p.is_symbol(";"))
        .filter(|statement| !statement.is_empty());
    let Some(first) = statements.next() else { return StatementFacts::default() };
    let mut facts = inspect_one(first, dialect);
    let stores_program = facts.kind == Ddl && first.iter().any(|p| p.is("BEGIN"));
    for other in statements {
        let other = inspect_one(other, dialect);
        facts.changes_transaction_mode |= other.changes_transaction_mode;
        facts.keeps_state = true;
        facts.changes_context = true;
        facts.row_limit = RowLimit::Own;
        // Statements inside a stored program do not run now.
        if !stores_program {
            facts.kind = Unknown;
            facts.affects_every_row |= other.affects_every_row;
        }
    }
    if doubtful && matches!(facts.kind, Read | Session) {
        facts.kind = Unknown;
        facts.keeps_state = true;
        facts.changes_context = true;
    }
    StatementFacts { holds_password, ..facts }
}

/// Whether a statement names the password of an account, as in `IDENTIFIED BY`,
/// `SET PASSWORD` or `SOURCE_PASSWORD = '…'`. Columns with such a name do not
/// count.
fn holds_password(parts: &[Part<'_>]) -> bool {
    let verbs = ["CREATE", "ALTER", "GRANT", "SET", "CHANGE", "START", "CLONE"];
    let mut managing = false;
    let mut begins = true;
    parts.iter().enumerate().any(|(at, part)| {
        if std::mem::take(&mut begins) {
            managing = part.is_any(&verbs);
        }
        begins = part.kind == TokenKind::Delimiter || part.is_symbol(";");
        let word = matches!(part.kind, TokenKind::ReservedWord | TokenKind::Word);
        if !managing || !word {
            return false;
        }
        let mut next = parts[at + 1..].iter().skip_while(|p| p.is_symbol("=") || p.is_symbol(":="));
        part.is("IDENTIFIED")
            || (part.is("PASSWORD") && at > 0 && parts[at - 1].is("SET"))
            || (part.text.to_ascii_uppercase().ends_with("PASSWORD")
                && next.next().is_some_and(|p| p.kind == TokenKind::Text))
    })
}

/// The tokens that matter, and whether the server might see something else.
fn parts<'a>(text: &'a str, dialect: &MySql) -> (Vec<Part<'a>>, bool) {
    let mut parts = Vec::<Part<'a>>::new();
    // The server ends a line comment at a zero byte; the lexer does not.
    let mut doubtful = text.contains('\0');
    let mut depth = 0_usize;
    let mut open_comments = 0;
    let mut adjacent = false;
    let mut after_version = false;
    for token in Lexer::new(text, dialect) {
        let piece = &text[token.span.range()];
        // `/*!123` and `/*!8040001`: the manual and servers read these differently.
        doubtful |= after_version && piece.starts_with(|c: char| c.is_ascii_digit());
        after_version = false;
        doubtful |= !token.closed;
        match token.kind {
            TokenKind::Whitespace => {}
            // A comment for newer servers. The version may be out of date.
            TokenKind::Comment => doubtful |= piece.starts_with("/*!"),
            TokenKind::ExecutableCommentStart => {
                // Servers differ on nesting, and older ones on six digits.
                doubtful |= open_comments > 0 || piece.len() == "/*!080400".len();
                open_comments += 1;
                after_version = true;
            }
            TokenKind::ExecutableCommentEnd => open_comments -= 1,
            kind => {
                doubtful |= matches!(kind, TokenKind::Unknown | TokenKind::ClientCommand)
                    // Quotes a text from some version on, and is a name before it.
                    || (piece.starts_with('$') && kind != TokenKind::Delimiter);
                let closes = kind == TokenKind::Punctuation && piece == ")";
                if closes {
                    doubtful |= depth == 0;
                    depth = depth.saturating_sub(1);
                }
                parts.push(Part { kind, text: piece, depth, adjacent });
                if kind == TokenKind::Punctuation && piece == "(" {
                    depth += 1;
                }
            }
        }
        adjacent = !token.is_trivia();
    }
    (parts, doubtful || open_comments > 0 || depth > 0)
}

fn of(kind: StatementKind) -> StatementFacts {
    StatementFacts { kind, ..StatementFacts::default() }
}

fn inspect_one(parts: &[Part<'_>], dialect: &MySql) -> StatementFacts {
    let facts = safety(parts, dialect);
    let inner = without_parentheses(parts);
    let Some(first) = inner.first() else { return facts };
    let second = |words: &[&str]| inner.get(1).is_some_and(|p| p.is_any(words));
    let has = |word: &str| inner.iter().any(|p| p.is(word));
    let limited = inner.iter().any(|p| p.depth == first.depth && p.is("LIMIT"));
    let is_query = first.is_symbol("(")
        || first.is_any(&["SELECT", "TABLE", "VALUES"])
        || (first.is("WITH")
            && main_of_with(inner)
                .is_none_or(|at| inner[at].is_any(&["SELECT", "TABLE", "VALUES"])));
    let row_limit = if first.is_any(&["EXPLAIN", "DESCRIBE", "DESC"]) || (is_query && has("INTO")) {
        RowLimit::Harmful
    } else if (is_query || first.is("SHOW")) && !limited {
        RowLimit::Applies
    } else {
        RowLimit::Own
    };
    let assigns = inner.iter().any(|p| p.is_symbol(":="));
    let keeps_state = match facts.kind {
        Read => false,
        Ddl => has("TEMPORARY"),
        _ if first.is_any(&["WITH", "INSERT", "UPDATE", "DELETE", "REPLACE", "LOAD"])
            || first.is_any(&["USE", "BEGIN", "START", "COMMIT", "ROLLBACK", "SAVEPOINT"])
            || first.is_any(&["RELEASE", "ANALYZE", "CHECK", "OPTIMIZE", "REPAIR", "KILL"]) =>
        {
            assigns
        }
        _ => true,
    };
    let changes_context = facts.kind == Unknown
        || first.is_any(&["USE", "SET"])
        || (first.is("DROP") && second(&["DATABASE", "SCHEMA"]));
    StatementFacts { row_limit, keeps_state, changes_context, ..facts }
}

/// A statement without parentheses around all of it.
fn without_parentheses<'p, 'a>(mut parts: &'p [Part<'a>]) -> &'p [Part<'a>] {
    while let [first, inner @ .., last] = parts
        && first.is_symbol("(")
        && last.is_symbol(")")
        && !inner.iter().any(|p| p.is_symbol(")") && p.depth == first.depth)
    {
        parts = inner;
    }
    parts
}

/// Where the statement after the CTEs begins.
fn main_of_with(parts: &[Part<'_>]) -> Option<usize> {
    let depth = parts.first()?.depth;
    parts.iter().position(|p| {
        p.depth == depth
            && p.is_any(&["SELECT", "TABLE", "VALUES", "UPDATE", "DELETE", "INSERT", "REPLACE"])
    })
}

/// What the safety checks need.
fn safety(parts: &[Part<'_>], dialect: &MySql) -> StatementFacts {
    let Some(first) = parts.first() else { return of(Unknown) };
    let second = |words: &[&str]| parts.get(1).is_some_and(|p| p.is_any(words));
    if first.is_symbol("(") {
        return of(query(parts, dialect));
    }
    if !matches!(first.kind, TokenKind::ReservedWord | TokenKind::Word) {
        return of(Unknown);
    }
    let verb = first.text.to_ascii_uppercase();
    match verb.as_str() {
        "SELECT" | "TABLE" | "VALUES" => of(query(parts, dialect)),
        "SHOW" | "HELP" | "CHECKSUM" | "DO" => of(effects(parts, dialect)),
        "EXPLAIN" | "DESCRIBE" | "DESC" => explain(parts, dialect),
        "WITH" => with(parts, dialect),
        "HANDLER" => of(effects(parts, dialect).max_with(Session)),

        "UPDATE" | "DELETE" => StatementFacts {
            affects_every_row: !parts.iter().any(|p| p.depth == 0 && p.is_any(&["WHERE", "LIMIT"])),
            ..of(Write)
        },
        "INSERT" | "REPLACE" | "LOAD" | "IMPORT" | "CALL" => of(Write),
        "KILL" | "LOCK" | "FLUSH" | "RESET" | "PURGE" | "BINLOG" | "CACHE" | "CHANGE" | "STOP"
        | "SHUTDOWN" | "RESTART" | "CLONE" | "ANALYZE" | "CHECK" | "OPTIMIZE" | "REPAIR" => {
            of(Write)
        }
        "XA" => of(if second(&["RECOVER"]) { Read } else { Write }),

        "DROP" if second(&["PREPARE"]) => of(Session),
        "CREATE" | "ALTER" | "DROP" | "RENAME" | "TRUNCATE" | "GRANT" | "REVOKE" | "INSTALL"
        | "UNINSTALL" => of(Ddl),

        "START" if second(&["TRANSACTION"]) => {
            StatementFacts { changes_transaction_mode: names_access_mode(parts), ..of(Session) }
        }
        "START" => of(Write),
        "BEGIN" if parts.len() == 1 || (parts.len() == 2 && second(&["WORK"])) => of(Session),
        "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "USE" | "UNLOCK" | "DEALLOCATE"
        | "SIGNAL" | "RESIGNAL" | "GET" => of(effects(parts, dialect).max_with(Session)),
        "SET" => set(parts, dialect),
        // PREPARE and EXECUTE run text we cannot see. The rest is either only
        // valid inside a stored program or newer than this code.
        _ => of(Unknown),
    }
}

impl StatementKind {
    /// The kind with more consequences.
    fn max_with(self, other: Self) -> Self {
        let rank = |kind| match kind {
            Read => 0,
            Session => 1,
            Unknown => 2,
            Write => 3,
            Ddl => 4,
        };
        if rank(other) > rank(self) { other } else { self }
    }
}

/// A query, which might still write.
fn query(parts: &[Part<'_>], dialect: &MySql) -> StatementKind {
    let mut kind = effects(parts, dialect);
    for (at, part) in parts.iter().enumerate() {
        let next = parts.get(at + 1);
        let next_is = |words: &[&str]| next.is_some_and(|n| n.is_any(words));
        let found = if part.is("INTO") {
            match next {
                Some(n) if n.is_any(&["OUTFILE", "DUMPFILE"]) => Write,
                Some(n) if n.kind == TokenKind::Variable => Session,
                _ => Unknown,
            }
        } else if (part.is("FOR") && next_is(&["UPDATE", "SHARE"]))
            || (part.is("LOCK") && next_is(&["IN"]))
        {
            Write
        } else if part.kind == TokenKind::ReservedWord
            // INSERT() and REPLACE() are also functions.
            && !next.is_some_and(|n| n.is_symbol("("))
            && part.is_any(&[
                "ALTER", "CALL", "CREATE", "DELETE", "DROP", "GRANT", "INSERT", "KILL", "LOAD",
                "RENAME", "REPLACE", "REVOKE", "UPDATE",
            ])
        {
            Unknown // no query contains these
        } else {
            Read
        };
        kind = kind.max_with(found);
    }
    kind
}

/// What the expressions in a statement do: functions and variable assignments.
fn effects(parts: &[Part<'_>], dialect: &MySql) -> StatementKind {
    let mut kind = Read;
    for (at, part) in parts.iter().enumerate() {
        if part.is_symbol(":=") {
            kind = kind.max_with(Session);
        }
        if at == 0 || !part.is_symbol("(") {
            continue;
        }
        let name = &parts[at - 1];
        let quoted = name.kind == TokenKind::QuotedName;
        if !quoted && name.kind != TokenKind::Word {
            continue;
        }
        let before = at.checked_sub(2).map(|i| &parts[i]);
        let qualified = before.is_some_and(|b| b.is_symbol("."));
        // `WITH x (a) AS (…)`, `AS x (a)`, `(…) x (a)` and `CAST(a AS datetime(6))`.
        let is_alias = before
            .is_some_and(|b| b.is_any(&["AS", "WITH", "RECURSIVE"]) || b.is_symbol(")"))
            || (before.is_some_and(|b| b.is_symbol(",")) && columns_of_cte(&parts[at..]));
        if is_alias || (!quoted && !qualified && is_grammar_word(name.text)) {
            continue;
        }
        let stored = quoted
            || qualified
            || (!part.adjacent && !dialect.ignore_space && needs_adjacent_parenthesis(name.text));
        kind = kind.max_with(match function_effect(name.text) {
            _ if stored => Unknown,
            FunctionEffect::Reads => Read,
            FunctionEffect::Writes => Write,
            FunctionEffect::Unknown => Unknown,
        });
    }
    kind
}

/// Whether these parentheses are followed by `AS (`, as in a list of CTEs.
fn columns_of_cte(parts: &[Part<'_>]) -> bool {
    let depth = parts[0].depth;
    let close = parts.iter().skip(1).position(|p| p.is_symbol(")") && p.depth == depth);
    let after = |n| close.and_then(|close| parts.get(close + 1 + n));
    after(1).is_some_and(|p| p.is("AS")) && after(2).is_some_and(|p| p.is_symbol("("))
}

/// `WITH … SELECT`, `UPDATE` or `DELETE`.
fn with(parts: &[Part<'_>], dialect: &MySql) -> StatementFacts {
    match main_of_with(parts) {
        Some(at) if !parts[at].is_any(&["SELECT", "TABLE", "VALUES"]) => {
            inspect_one(&parts[at..], dialect)
        }
        _ => of(query(parts, dialect)),
    }
}

fn explain(parts: &[Part<'_>], dialect: &MySql) -> StatementFacts {
    let statement = parts.iter().position(|p| {
        p.is_symbol("(")
            || p.is_any(&[
                "SELECT", "WITH", "TABLE", "VALUES", "UPDATE", "DELETE", "INSERT", "REPLACE",
            ])
    });
    let (options, explained) = parts.split_at(statement.unwrap_or(parts.len()));
    // Only these positions: a table may be called `analyze` in quotes.
    if options.iter().any(|p| p.is("ANALYZE")) {
        return inspect_one(explained, dialect); // it runs the statement
    }
    // Without ANALYZE nothing runs, except stored functions in derived tables.
    let kind = match effects(explained, dialect) {
        Write | Unknown => Unknown,
        _ => Read,
    };
    // EXPLAIN INTO @variable
    of(if options.iter().any(|p| p.is("INTO")) { kind.max_with(Session) } else { kind })
}

/// `READ WRITE` or `READ ONLY`.
fn names_access_mode(parts: &[Part<'_>]) -> bool {
    parts.windows(2).any(|pair| pair[0].is("READ") && pair[1].is_any(&["WRITE", "ONLY"]))
}

fn set(parts: &[Part<'_>], dialect: &MySql) -> StatementFacts {
    let rest = &parts[1..];
    let word = |at: usize, words: &[&str]| rest.get(at).is_some_and(|p| p.is_any(words));
    let is_value = |at: usize| rest.get(at).is_some_and(|p| p.is_symbol("=") || p.is_symbol(":="));
    if rest.is_empty() {
        return of(Unknown);
    }
    if word(0, &["PASSWORD"]) {
        return of(Ddl); // changes the account, with or without FOR
    }
    if !is_value(1) {
        if word(0, &["DEFAULT"]) && word(1, &["ROLE"]) {
            return of(Ddl);
        }
        if word(0, &["RESOURCE"]) {
            return of(Write); // may move other sessions
        }
        if word(0, &["ROLE"]) {
            return of(Session);
        }
        let scoped = word(0, &["GLOBAL", "SESSION", "LOCAL"]);
        if word(usize::from(scoped), &["TRANSACTION"]) {
            return StatementFacts {
                kind: if word(0, &["GLOBAL"]) { Write } else { Session },
                changes_transaction_mode: names_access_mode(rest),
                ..StatementFacts::default()
            };
        }
    }
    // A list of assignments. Subqueries may hold a locking read.
    let mut facts = of(query(rest, dialect).max_with(Session));
    for assignment in rest.split(|p| p.depth == 0 && p.is_symbol(",")) {
        let target =
            assignment.split(|p| p.is_symbol("=") || p.is_symbol(":=")).next().unwrap_or_default();
        for part in target {
            let name = part.text.trim_start_matches('@').to_ascii_lowercase();
            let system = part.kind != TokenKind::Variable || part.text.starts_with("@@");
            let scope = name.split('.').next().unwrap_or_default();
            if system && matches!(scope, "global" | "persist" | "persist_only") {
                facts.kind = facts.kind.max_with(Write);
            }
            let variable = name.rsplit('.').next().unwrap_or_default().trim_matches(['`', '"']);
            if system && matches!(variable, "transaction_read_only" | "tx_read_only") {
                facts.changes_transaction_mode = true;
            }
        }
    }
    facts
}
