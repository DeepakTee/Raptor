//! Proves that the runner notices what it should, with an engine that always
//! gives the same answer.

use raptor_catalog::CatalogSnapshot;
use raptor_sql::{
    CompletionItem, CompletionList, CompletionRequest, Diagnostic, DiagnosticKind, ItemKind,
    Language, Span, StatementFacts, StatementSpan, Token, mysql::MySql,
};

use crate::{catalogs, check, format};

type Change = fn(&mut CompletionList);

/// Offers `id` and `name` at any cursor, after the given change, and underlines
/// the first three bytes.
struct Stub(Change);

impl Language for Stub {
    fn complete(&self, r: &CompletionRequest<'_>, catalog: &CatalogSnapshot) -> CompletionList {
        let item = |label: &str, kind| CompletionItem {
            label: label.into(),
            insert: format!("`{label}`"),
            cursor: None,
            kind,
            detail: Some("bigint, customers".into()),
            comment: Some("A comment".into()),
        };
        let mut list = CompletionList {
            document_version: r.document_version,
            catalog_version: catalog.version(),
            replace: Span::new(r.cursor, r.cursor),
            items: vec![item("id", ItemKind::KeyColumn), item("name", ItemKind::Column)],
            inline: Some("rest".into()),
        };
        (self.0)(&mut list);
        list
    }

    fn diagnose(&self, _: &str, _: Option<&str>, _: &CatalogSnapshot) -> Vec<Diagnostic> {
        let kind = DiagnosticKind::UnknownTable;
        vec![Diagnostic { span: Span::new(0, 3), kind, message: String::new() }]
    }

    fn tokens(&self, text: &str) -> Vec<Token> {
        MySql::default().tokens(text)
    }

    fn split(&self, text: &str) -> Vec<StatementSpan> {
        MySql::default().split(text)
    }

    fn inspect(&self, statement: &str) -> StatementFacts {
        MySql::default().inspect(statement)
    }

    fn quote_name(&self, name: &str) -> String {
        MySql::default().quote_name(name)
    }

    fn quote_text(&self, text: &str) -> String {
        text.into()
    }
}

fn run(sql: &str, expectation: &str) -> Result<(), String> {
    run_with(Stub(|_| {}), sql, expectation)
}

fn run_with(stub: Stub, sql: &str, expectation: &str) -> Result<(), String> {
    let text = format!("case: a stub case\nrule: some.rule\nsql: {sql}\n{expectation}\n");
    let cases = format::parse("stub.txt", &text).expect("the case is well formed");
    check::run(&cases[0], &stub, &catalogs::for_case(&cases[0]))
}

#[test]
fn a_right_case_passes_and_a_wrong_one_is_named() {
    assert_eq!(run("SELECT |", "first: id"), Ok(()));
    let failure = run("SELECT |", "first: name").unwrap_err();
    for part in ["a stub case", "stub.txt:1", "some.rule", "SELECT |", "expected first: name"] {
        assert!(failure.contains(part), "`{part}` is missing from:\n{failure}");
    }
}

#[test]
fn every_expectation_can_pass_and_fail() {
    for (right, wrong) in [
        ("first: id, name", "first: id, name, email"),
        ("exactly: id, name", "exactly: id"),
        ("exactly: [key column], [column]", "exactly: name, id"),
        ("include: name", "include: name, email"),
        ("exclude: email", "exclude: email, name"),
        ("exclude: [function]", "exclude: [key column]"),
        ("before: id, name", "before: name, id"),
        ("before: id", "before: id, email"),
        ("inserts: id => `id`", "inserts: id => id"),
        ("inserts: name => `name`", "inserts: email => `email`"),
        ("result: id => SELECT `id`", "result: id => SELECT id"),
        ("detail: id => customers", "detail: id => orders"),
        ("comment: id => A comment", "comment: id => A"),
        ("kind: id => key column", "kind: id => column"),
        ("count: 2", "count: 3"),
        ("inline: rest", "inline: none"),
    ] {
        assert_eq!(run("SELECT |", right), Ok(()), "{right}");
        assert!(run("SELECT |", wrong).is_err(), "{wrong}");
    }
    assert!(run("SELECT |", "popup: none").is_err());
    assert_eq!(run("foo bar", "errors: table foo"), Ok(()));
    for wrong in ["errors: none", "errors: column foo", "errors: table bar"] {
        assert!(run("foo bar", wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_bad_list_fails_whatever_the_case_expects() {
    let changes: [(Change, &str); 4] = [
        (|list| list.items.push(list.items[0].clone()), "listed twice"),
        (|list| list.replace = Span::new(0, 2), "does not hold the cursor"),
        (|list| list.document_version += 1, "wrong document or catalog version"),
        (
            |list| {
                for n in 0..200 {
                    let label = format!("c{n}");
                    list.items.push(CompletionItem { label, ..list.items[0].clone() });
                }
            },
            "202 entries, more than 200",
        ),
    ];
    for (change, expected) in changes {
        let failure = run_with(Stub(change), "SELECT |", "include: id").unwrap_err();
        assert!(failure.contains(expected), "{failure}");
    }
}

#[test]
fn mistakes_in_a_file_are_reported_with_their_line() {
    for (text, expected) in [
        ("sql: SELECT |", "x.txt:1: a case starts with"),
        ("case: a\nrule: r\nsql: SELECT\nfirst: id", "x.txt:1: a: the query needs exactly one"),
        ("case: a\nrule: r\nsql: a | b |\nfirst: id", "exactly one cursor"),
        ("case: a\nrule: r\nsql: |", "expects nothing"),
        ("case: a\nsql: |\nfirst: id", "no `rule`"),
        ("case: a\nfrist: id", "x.txt:2: `frist` is not a known word"),
        ("case: a\nexclude: [colum]", "x.txt:2: no kind"),
        ("case: a\ninserts: id", "x.txt:2: write it as"),
        ("case: a\ncatalog: nope", "x.txt:2: no catalog"),
        ("case: a\nrule: r\nsql: a\nerrors: none\ncount: 1", "cannot be mixed"),
        ("case: a\ncase: a", "x.txt:2: another case"),
        ("nonsense", "x.txt:1: a line looks like"),
    ] {
        let mistakes = format::parse("x.txt", text).expect_err(text).join("\n");
        assert!(mistakes.contains(expected), "{text}\ngave: {mistakes}");
    }
}
