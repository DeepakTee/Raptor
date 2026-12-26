//! Placeholders for values, and filling them in (PAR-1 to PAR-4).
//!
//! A value becomes one literal. What was built is read again, and anything else
//! than that one literal in the place of each placeholder is refused, so that no
//! value can change what a statement is.

use std::{fmt, ops::Range};

use serde::{Deserialize, Serialize};

use crate::{Language, Span, Token, TokenKind};

/// A place in a statement that waits for a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placeholder {
    /// Where it is in the statement.
    pub span: Span,
    /// As it is written: `:name`, `$1` or `?`. Each `?` waits for a value of its
    /// own, and the others share one if they have the same name.
    pub name: String,
}

/// A value for a placeholder.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Literal {
    /// `NULL`.
    Null,
    /// A decimal number, as it was typed.
    Number(String),
    /// Anything else. It gets quotes.
    Text(String),
}

impl Literal {
    /// Whether [`Self::Number`] accepts this text: digits, and at most a sign, a
    /// point and an exponent. Other ways to write a number are left out, because
    /// older servers read `0x1F` or `1_000` as a number and a name.
    pub fn is_number(text: &str) -> bool {
        let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
        let unsigned = |text: &str| text.strip_prefix(['+', '-']).unwrap_or(text).to_owned();
        let text = unsigned(text.trim());
        let (mantissa, exponent) = match text.split_once(['e', 'E']) {
            Some((mantissa, exponent)) => (mantissa, Some(unsigned(exponent))),
            None => (&*text, None),
        };
        let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        digits(whole)
            && digits(part)
            && whole.len() + part.len() > 0
            && exponent.is_none_or(|e| !e.is_empty() && digits(&e))
    }
}

impl fmt::Debug for Literal {
    /// Leaves out the value, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Null => "Null",
            Self::Number(_) => "Number",
            Self::Text(_) => "Text",
        })
    }
}

/// Why a value cannot be filled in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ValueProblem {
    /// It was meant to be a number and is none.
    NotANumber,
    /// It holds a zero byte, which would end the statement.
    ZeroByte,
    /// The statement would not be the same one with a literal in this place, as
    /// between two texts, which the server joins.
    Place,
}

impl fmt::Display for ValueProblem {
    /// One plain sentence.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotANumber => "This is not a number.",
            Self::ZeroByte => "A value cannot hold a zero byte.",
            Self::Place => "A value cannot be filled in at this place. Write it in the statement.",
        })
    }
}

/// A statement with its values in place.
#[derive(Clone, PartialEq, Eq)]
pub struct Filled {
    /// The statement.
    pub text: String,
    /// Each placeholder, and what is there now.
    places: Vec<(Span, Span)>,
}

impl fmt::Debug for Filled {
    /// Leaves out the text (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Filled").field("places", &self.places.len()).finish_non_exhaustive()
    }
}

impl Filled {
    /// Where a place in the filled text was before. Inside a value, that is the
    /// start of its placeholder (PAR-7).
    pub fn original(&self, at: usize) -> usize {
        let before = self.places.partition_point(|(_, now)| now.start <= at);
        match before.checked_sub(1).map(|last| self.places[last]) {
            Some((was, now)) if at < now.end => was.start,
            Some((was, now)) => was.end + (at - now.end),
            None => at,
        }
    }

    /// Whether anything was filled in.
    pub fn has_values(&self) -> bool {
        !self.places.is_empty()
    }
}

/// The length of the `:name` that a text starts with, or 0.
pub(crate) fn placeholder_length(text: &[u8]) -> usize {
    let name = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_' || *b >= 0x80;
    match text {
        [b':', first, ..] if name(first) && !first.is_ascii_digit() => {
            1 + text[1..].iter().take_while(|b| name(b)).count()
        }
        _ => 0,
    }
}

/// Finds the placeholders of one statement.
pub(crate) fn find(text: &str, language: &(impl Language + ?Sized)) -> Vec<Placeholder> {
    let tokens = language.tokens(text);
    if keeps_placeholders(text, &tokens) {
        return Vec::new();
    }
    let mut found = Vec::new();
    // Another server may take what is in there for a comment.
    let mut in_executable_comment = false;
    for token in tokens {
        match token.kind {
            TokenKind::ExecutableCommentStart => in_executable_comment = true,
            TokenKind::ExecutableCommentEnd => in_executable_comment = false,
            TokenKind::Placeholder if !in_executable_comment => {
                let name = text[token.span.range()].to_owned();
                found.push(Placeholder { span: token.span, name });
            }
            _ => {}
        }
    }
    found
}

/// Whether what looks like a placeholder belongs to the statement: in a routine,
/// `$1` is its argument, and `PREPARE` and a generic plan have parameters.
fn keeps_placeholders(text: &str, tokens: &[Token]) -> bool {
    const ROUTINES: &[&str] = &["FUNCTION", "PROCEDURE", "TRIGGER", "EVENT"];
    const OTHERS: &[&str] = &[
        "TABLE", "VIEW", "INDEX", "DATABASE", "SCHEMA", "USER", "ROLE", "TYPE", "RULE", "AS",
        "SELECT",
    ];
    let words = || {
        let words =
            tokens.iter().filter(|t| matches!(t.kind, TokenKind::Word | TokenKind::ReservedWord));
        words.map(|t| &text[t.span.range()])
    };
    let is = |word: &str, list: &[&str]| list.iter().any(|w| w.eq_ignore_ascii_case(word));
    match words().next() {
        Some(first) if is(first, &["CREATE", "ALTER"]) => words()
            .find(|word| is(word, ROUTINES) || is(word, OTHERS))
            .is_some_and(|word| is(word, ROUTINES)),
        Some(first) if is(first, &["PREPARE"]) => true,
        Some(first) if is(first, &["EXPLAIN"]) => words().any(|w| is(w, &["GENERIC_PLAN"])),
        _ => false,
    }
}

/// Puts a literal in the place of each placeholder. Fails with the number of the
/// value that does not fit.
pub(crate) fn fill(
    text: &str,
    values: &[Literal],
    language: &(impl Language + ?Sized),
) -> Result<Filled, (usize, ValueProblem)> {
    let found = find(text, language);
    let mut filled = String::with_capacity(text.len());
    let mut places = Vec::with_capacity(found.len());
    let mut done = 0;
    for (number, place) in found.iter().enumerate() {
        let literal = match values.get(number) {
            None => return Err((number, ValueProblem::Place)),
            Some(Literal::Null) => "NULL".to_owned(),
            Some(Literal::Number(value)) if Literal::is_number(value) => value.trim().to_owned(),
            Some(Literal::Number(_)) => return Err((number, ValueProblem::NotANumber)),
            Some(Literal::Text(value)) => language.quote_text(value),
        };
        if literal.contains('\0') {
            return Err((number, ValueProblem::ZeroByte));
        }
        filled.push_str(&text[done..place.span.end - place.name.len()]);
        // Next to other characters it could become a part of something else, as
        // `-5` after a minus sign becomes a comment.
        let apart = |c: char| c.is_whitespace() || "(,[".contains(c);
        let signed = literal.starts_with(['+', '-']);
        let start = filled.len();
        if !filled.is_empty()
            && !filled.ends_with(|c| apart(c) || (c == '=' && !signed && !filled.ends_with(":=")))
        {
            filled.push(' ');
        }
        filled.push_str(&literal);
        done = place.span.end;
        let rest = &text[done..];
        if !rest.is_empty() && !rest.starts_with(|c: char| c.is_whitespace() || "),;:]".contains(c))
        {
            filled.push(' ');
        }
        places.push((place.span, Span::new(start, filled.len())));
    }
    filled.push_str(&text[done..]);
    let filled = Filled { text: filled, places };
    match check(text, &filled, values, language) {
        Some(number) => Err((number, ValueProblem::Place)),
        None => Ok(filled),
    }
}

/// Reads the filled text again. Returns the first value that is not exactly one
/// literal among tokens that are the same as before.
fn check(
    text: &str,
    filled: &Filled,
    values: &[Literal],
    language: &(impl Language + ?Sized),
) -> Option<usize> {
    if filled.places.is_empty() {
        return None;
    }
    let before = visible(language.tokens(text));
    let after = visible(language.tokens(&filled.text));
    let is_text = |at: Option<&Token>| at.is_some_and(|t| t.kind == TokenKind::Text);
    // Comments between two texts do not keep them apart.
    let beside = |range: Range<usize>| {
        let neighbor = after[..range.start].iter().rev().find(|t| !t.is_trivia());
        is_text(neighbor) || is_text(after[range.end..].iter().find(|t| !t.is_trivia()))
    };
    let mut now = 0;
    let mut number = 0;
    for token in before {
        let last = number.min(filled.places.len() - 1);
        if filled.places.get(number).is_some_and(|(was, _)| *was == token.span) {
            let place = filled.places[number].1;
            let start = now;
            if after.get(now).is_some_and(|t| {
                t.kind == TokenKind::Operator
                    && matches!(&filled.text[t.span.range()], "+" | "-")
                    && matches!(values[number], Literal::Number(_))
            }) {
                now += 1;
            }
            let wanted = match values[number] {
                Literal::Null => TokenKind::ReservedWord,
                Literal::Number(_) => TokenKind::Number,
                Literal::Text(_) => TokenKind::Text,
            };
            let literal = after.get(now).filter(|t| {
                let whole = filled.text[place.range()].trim_end().len() + place.start;
                t.kind == wanted && t.closed && t.span.end == whole
            });
            now += 1;
            if literal.is_none() || (wanted == TokenKind::Text && beside(start..now)) {
                return Some(number);
            }
            number += 1;
        } else {
            let same = after.get(now).is_some_and(|t| {
                t.kind == token.kind
                    && t.closed == token.closed
                    && filled.text[t.span.range()] == text[token.span.range()]
            });
            if !same {
                return Some(last);
            }
            now += 1;
        }
    }
    (now != after.len()).then(|| filled.places.len() - 1)
}

fn visible(mut tokens: Vec<Token>) -> Vec<Token> {
    tokens.retain(|t| t.kind != TokenKind::Whitespace);
    tokens
}

/// What is known about the value that a placeholder waits for.
#[derive(Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ValueHint {
    /// The column that it is compared with or assigned to.
    pub column: Option<String>,
    /// The type of that column, as the server writes it.
    pub type_name: Option<String>,
    /// A number fits.
    pub number: bool,
    /// The only values that the column can have, if its type lists them.
    pub choices: Vec<String>,
}

impl fmt::Debug for ValueHint {
    /// Leaves out names of the schema (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValueHint").field("number", &self.number).finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use raptor_catalog::{
        ServerSettings, ServerVersion,
        test_support::{shop_and_billing, snapshot},
    };

    use super::*;
    use crate::{
        CompletionRequest, CompletionTrigger, StatementKind, mysql::MySql, postgres::Postgres,
    };

    fn names(language: &dyn Language, text: &str) -> Vec<String> {
        language.placeholders(text).into_iter().map(|p| p.name).collect()
    }

    fn text(value: &str) -> Literal {
        Literal::Text(value.into())
    }

    fn number(value: &str) -> Literal {
        Literal::Number(value.into())
    }

    fn filled(language: &dyn Language, text: &str, values: &[Literal]) -> String {
        language.fill(text, values).unwrap_or_else(|e| panic!("{text}: {e:?}")).text
    }

    #[test]
    fn mysql_has_names_and_question_marks() {
        let mysql = MySql::default();
        for (text, expected) in [
            ("SELECT * FROM t WHERE a = :a AND b IN (?, :größe_2)", &[":a", "?", ":größe_2"][..]),
            ("SELECT @a:=1, @b := :b, @c:=:c", &[":b", ":c"]),
            ("SELECT ':a', \":b\", `:c` -- :d\n, /* :e ? */ :f # ?", &[":f"]),
            ("SELECT /*!80000 :a, ? */ :b", &[":b"]),
            ("SELECT a->'$.x', a->>\"$.y\" = ?", &["?"]),
            ("SELECT x:y, 1:z, 'a':b, (a):c, ::d, :1, : e", &[]),
            ("lbl:LOOP", &[]),
            ("CREATE PROCEDURE p() BEGIN SELECT ?, :a; END", &[]),
            ("CREATE DEFINER = `a`@`b` TRIGGER t BEFORE INSERT ON x FOR EACH ROW SET @a = :a", &[]),
            ("CREATE TABLE x AS SELECT :a", &[":a"]),
        ] {
            assert_eq!(names(&mysql, text), expected, "{text}");
        }
    }

    #[test]
    fn postgres_has_names_and_numbers() {
        let postgres = Postgres::default();
        for (text, expected) in [
            ("SELECT $1, :a, $1 WHERE b = :a::int", &["$1", ":a", "$1", ":a"][..]),
            ("SELECT a::int, 'x'::text, (a)::b, f(a := 1, b := :b)", &[":b"]),
            // The colon of a slice, in all its forms.
            ("SELECT a[1:n], a[:n], a[1 :n], a[f(1) :n], a[b[1] :n]", &[]),
            ("SELECT a[1:(:n)], a[f(:m)]", &[":n", ":m"]),
            ("SELECT ARRAY[:a, :b], array[[:c], [:d]], ARRAY[a[1 :n]]", &[":a", ":b", ":c", ":d"]),
            ("SELECT j->:a, j ->> :b, j ? 'x', j ?| :c, j @> :d", &[":a", ":b", ":c", ":d"]),
            ("SELECT $$ :a $1 $$, $b$ :b $b$, ':c', E'\\':d', \":e\" -- :f\n/* :g */", &[]),
            ("CREATE OR REPLACE FUNCTION f(int) RETURNS int RETURN $1 + :a", &[]),
            ("PREPARE p AS SELECT $1", &[]),
            ("EXPLAIN (GENERIC_PLAN) SELECT $1", &[]),
            ("EXPLAIN SELECT $1", &["$1"]),
        ] {
            assert_eq!(names(&postgres, text), expected, "{text}");
        }
    }

    #[test]
    fn values_become_literals() {
        let mysql = MySql::default();
        let postgres = Postgres::default();
        let evil = r"x\'; DROP TABLE t; -- ";
        let sql = "UPDATE t SET a = :a WHERE b=:b";
        assert_eq!(
            filled(&mysql, sql, &[text(evil), number(" 5 ")]),
            r"UPDATE t SET a = 'x\\''; DROP TABLE t; -- ' WHERE b=5"
        );
        assert_eq!(
            filled(&postgres, sql, &[text(evil), Literal::Null]),
            r"UPDATE t SET a = E'x\\''; DROP TABLE t; -- ' WHERE b=NULL"
        );
        // A sign never joins an operator or starts a comment.
        let minus = [number("-5"), number("-1.5e3")];
        assert_eq!(filled(&postgres, "SELECT 1-:a, 2=:b", &minus), "SELECT 1- -5, 2= -1.5e3");
        assert_eq!(filled(&mysql, "SELECT -?-?", &minus), "SELECT - -5 - -1.5e3");
        assert_eq!(
            filled(&postgres, "SELECT :a::date", &[text("2026-01-01")]),
            "SELECT '2026-01-01'::date"
        );
        // Never a national or hexadecimal text.
        assert_eq!(filled(&mysql, "SELECT x?", &[text("1f")]), "SELECT x '1f'");
    }

    #[test]
    fn what_is_no_literal_is_refused() {
        let mysql = MySql::default();
        let refused =
            |language: &dyn Language, text: &str, value| language.fill(text, &[value]).unwrap_err();
        for wrong in ["", "-", "1 OR 1=1", "0x1F", "1_000", "1e", ".", "--1", "1.2.3", "٣", "NaN"]
        {
            assert!(!Literal::is_number(wrong), "{wrong}");
            let problem = refused(&mysql, "SELECT ?", number(wrong));
            assert_eq!(problem, (0, ValueProblem::NotANumber), "{wrong}");
        }
        for right in ["0", "-1", "+1.5", ".5", "5.", "1E-3", "007"] {
            assert!(Literal::is_number(right), "{right}");
        }
        // Two texts would become one.
        for sql in ["SELECT ? 'alias'", "SELECT 'a' /* b */ ?", "SELECT ? \"alias\""] {
            assert_eq!(refused(&mysql, sql, text("a")), (0, ValueProblem::Place), "{sql}");
            assert!(mysql.fill(sql, &[number("1")]).is_ok(), "{sql}");
        }
        let zero = refused(&Postgres::default(), "SELECT $1", text("a\0b"));
        assert_eq!(zero, (0, ValueProblem::ZeroByte));
        assert_eq!(filled(&mysql, "SELECT ?", &[text("a\0b")]), r"SELECT 'a\0b'");
        assert_eq!(mysql.fill("SELECT ?, ?", &[Literal::Null]), Err((1, ValueProblem::Place)));
    }

    #[test]
    fn places_lead_back_to_the_statement_as_it_was_written() {
        let sql = "SELECT :a, x FROM t WHERE y = :long_name AND z";
        let filled = MySql::default().fill(sql, &[text("a long text"), number("1")]).unwrap();
        for word in ["SELECT", "x FROM", "WHERE", "AND", "z"] {
            let now = filled.text.find(word).unwrap();
            assert_eq!(filled.original(now), sql.find(word).unwrap(), "{word}");
        }
        let inside = filled.text.find("long text").unwrap();
        assert_eq!(filled.original(inside), sql.find(":a").unwrap());
        assert_eq!(filled.original(filled.text.len()), sql.len());
    }

    #[test]
    fn nothing_shows_a_value() {
        let filled = MySql::default().fill("SELECT ?", &[text("secret")]).unwrap();
        assert!(!format!("{filled:?} {:?}", text("secret")).contains("secret"));
    }

    #[test]
    fn a_placeholder_does_not_make_a_statement_doubtful() {
        for language in [&MySql::default() as &dyn Language, &Postgres::default()] {
            let facts = language.inspect("DELETE FROM t WHERE a = :a");
            assert_eq!((facts.kind, facts.affects_every_row), (StatementKind::Write, false));
            assert_eq!(language.classify("SELECT :a"), StatementKind::Read);
        }
    }

    #[test]
    fn completion_and_underlines_take_it_for_a_value() {
        let catalog = snapshot(shop_and_billing());
        for language in [&MySql::default() as &dyn Language, &Postgres::default()] {
            let found = |sql: &str| {
                let found = language.diagnose(sql, Some("shop"), &catalog);
                found.iter().map(|d| sql[d.span.range()].to_owned()).collect::<Vec<_>>()
            };
            assert_eq!(found("SELECT id, :a FROM orders WHERE created_at > DATE :b"), [""; 0]);
            assert_eq!(found("SELECT wrong FROM orders WHERE id IN (:a, :b)"), ["wrong"]);
            let labels = |sql: &str| {
                let request = CompletionRequest {
                    text: sql,
                    cursor: sql.len(),
                    document_version: 0,
                    catalog_version: catalog.version(),
                    server_version: ServerVersion::default(),
                    current_schema: Some("shop"),
                    recent: &[],
                    favorites: &[],
                    trigger: CompletionTrigger::Invoked,
                    cancelled: &|| false,
                };
                let found = language.complete(&request, &catalog).items;
                found.into_iter().map(|item| item.label).collect::<Vec<_>>()
            };
            // Nobody knows the name that the user makes up.
            assert_eq!(labels("SELECT * FROM orders WHERE status = :st"), [""; 0]);
            assert!(labels("SELECT * FROM orders WHERE id = :a ").contains(&"AND".into()));
        }
    }

    #[test]
    fn the_column_says_what_fits() {
        let catalog = snapshot(shop_and_billing());
        let hint = |language: &dyn Language, sql: &str| {
            let place = language.placeholders(sql)[0].span;
            language.value_hint(sql, place, Some("shop"), &catalog)
        };
        for language in [&MySql::default() as &dyn Language, &Postgres::default()] {
            for sql in [
                "SELECT * FROM orders o WHERE o.status = :s",
                "SELECT * FROM orders WHERE status IN (1, :s)",
                "UPDATE orders SET status=:s",
            ] {
                let found = hint(language, sql);
                assert_eq!(found.column.as_deref(), Some("status"), "{sql}");
                assert_eq!(found.choices, ["new", "paid", "sent"], "{sql}");
                assert!(!found.number, "{sql}");
            }
            assert!(hint(language, "SELECT * FROM orders WHERE id = :id").number);
            assert!(hint(language, "SELECT * FROM orders WHERE id > :id").number);
            assert!(hint(language, "SELECT * FROM orders LIMIT :n").number);
            assert_eq!(hint(language, "SELECT :a + 1"), ValueHint::default());
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        /// What the fuzz target checks too, with values that look like SQL.
        #[test]
        fn a_value_is_always_one_literal(
            value in r#"(['"`\\/*!#;$@. \n:?-]|/\*!|\*/|\$\$|é|a|0x|SELECT ){0,12}|.{0,12}"#,
            number in "[+-]?[0-9]{1,3}(\\.[0-9]{0,2})?(e[+-]?[0-9])?",
            modes in 0_usize..4,
        ) {
            let settings = |names: [&str; 2]| ServerSettings {
                version: ServerVersion::new(9, 7, 0),
                sql_modes: (0..2).filter(|n| modes & (1 << n) != 0).map(|n| names[n].into()).collect(),
                ..ServerSettings::default()
            };
            let mysql = MySql::new(&settings(["ANSI_QUOTES", "NO_BACKSLASH_ESCAPES"]));
            let postgres = Postgres::new(&settings(["BACKSLASH_ESCAPES", "x"]));
            let sql = "SELECT -:n-:t AS a FROM t WHERE b=:t AND c IN (:n,:t) -- end";
            for language in [&mysql as &dyn Language, &postgres] {
                let (number, value) = (Literal::Number(number.clone()), text(&value));
                let values = [&number, &value, &value, &number, &value].map(Clone::clone);
                match language.fill(sql, &values) {
                    Ok(filled) => prop_assert_eq!(names(language, &filled.text), Vec::<String>::new()),
                    Err((_, problem)) => prop_assert_eq!(problem, ValueProblem::ZeroByte),
                }
            }
        }
    }
}
