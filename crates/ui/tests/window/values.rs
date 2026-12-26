//! The form for the values of placeholders.

use gpui_kit::Entity;
use raptor_app::{
    ValueKind, ValueProblem,
    samples::{SampleAnswer, SampleRows, SampleServer},
};
use raptor_ui::{
    values::{Kind, ValuesForm},
    workspace::Sheet,
};

use crate::{
    results::{ran, with_text},
    support::App,
};

impl App {
    fn values_form(&mut self) -> Entity<ValuesForm> {
        self.wait("the form", |view, _| matches!(view.sheet(), Some(Sheet::Values(_))));
        self.draw();
        self.view.read_with(self.cx, |view, _| match view.sheet() {
            Some(Sheet::Values(form)) => form.clone(),
            _ => unreachable!(),
        })
    }

    /// The names in the form, and what is entered.
    fn entered(&mut self) -> Vec<(String, Kind, String)> {
        let form = self.values_form();
        let entered = form.read_with(self.cx, |form, cx| form.entered(cx));
        entered.into_iter().map(|(name, entered)| (name, entered.kind, entered.text)).collect()
    }
}

fn row(name: &str, kind: Kind, text: &str) -> (String, Kind, String) {
    (name.into(), kind, text.into())
}

#[test]
fn a_statement_with_placeholders_asks_for_values_and_keeps_them_for_the_tab() {
    let server = SampleServer::default();
    let sql = "SELECT * FROM orders WHERE id = :id AND status = :status AND id <> :id";
    let mut app = with_text(&server, sql);
    app.keys("cmd-enter");
    let form = app.values_form();
    // The column says what fits.
    let empty = [row(":id", Kind::Number, ""), row(":status", Kind::Text, "")];
    assert_eq!(app.entered(), empty);

    // Nothing is sent while a value is wrong.
    app.type_text("5 OR 1=1");
    app.keys("enter");
    let problems = form.read_with(app.cx, |form, _| form.problems());
    assert_eq!(problems, [Some(ValueProblem::NotANumber), None]);
    assert!(app.has_sheet());
    app.keys("cmd-a backspace");
    app.type_text("5");
    // Past the three kinds, to the next field.
    app.keys("tab tab tab tab");
    app.type_text("it's");
    app.keys("enter");
    app.over();
    let sent = "SELECT * FROM orders WHERE id = 5 AND status = 'it''s' AND id <> 5";
    assert_eq!(ran(&server), [sent]);
    assert!(!app.has_sheet());
    assert_eq!(app.text(), sql, "the tab stays as it was");
    assert!(app.messages().contains("id = 5"), "{}", app.messages());

    // The last values are there again, and one of the ENUM can be chosen.
    app.keys("cmd-enter");
    let last = [row(":id", Kind::Number, "5"), row(":status", Kind::Text, "it's")];
    assert_eq!(app.entered(), last);
    let form = app.values_form();
    app.cx.update(|window, cx| {
        form.update(cx, |form, cx| {
            form.choose(1, "paid".into(), window, cx);
            form.set_kind(0, Kind::Null, cx);
        });
    });
    app.keys("cmd-enter");
    app.over();
    let sent = "SELECT * FROM orders WHERE id = NULL AND status = 'paid' AND id <> NULL";
    assert_eq!(ran(&server).last().unwrap(), sent);

    app.keys("cmd-enter");
    app.values_form();
    app.keys("escape");
    app.draw();
    assert!(!app.has_sheet());
    assert_eq!(ran(&server).len(), 2, "Escape sends nothing");

    // Another tab knows nothing of them.
    app.keys("cmd-t");
    app.wait("the tab", |view, cx| view.tabs().read(cx).titles().len() == 2);
    app.draw();
    app.put(sql);
    app.keys("cmd-enter");
    assert_eq!(app.entered(), empty);
}

#[test]
fn values_are_forgotten_when_the_tab_closes_and_only_the_history_has_them() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "SELECT :word");
    app.keys("cmd-enter");
    app.values_form();
    app.type_text("rhubarb");
    app.keys("enter");
    app.over();
    app.settle();
    let mut folders = vec![app.path().to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if !path.to_string_lossy().contains("history") {
                let text = std::fs::read(&path).unwrap();
                let found = text.windows(7).any(|part| part == b"rhubarb");
                assert!(!found, "{} has the value", path.display());
            }
        }
    }

    app.keys("cmd-w");
    app.settle();
    app.keys("cmd-shift-t");
    app.wait("the tab", |view, cx| {
        view.editor(cx).is_some_and(|editor| editor.read(cx).text(cx).contains(":word"))
    });
    app.draw();
    app.keys("cmd-enter");
    assert_eq!(app.entered(), [row(":word", Kind::Text, "")]);
}

#[test]
fn values_come_before_the_question_about_every_row() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "UPDATE orders SET status = ?");
    app.keys("cmd-enter");
    app.values_form();
    app.type_text("paid");
    app.keys("enter");
    app.asked("changes every row");
    assert!(ran(&server).is_empty());
    app.keys("right enter");
    app.over();
    assert_eq!(ran(&server), ["UPDATE orders SET status = 'paid'"]);
}

#[test]
fn load_all_rows_repeats_the_statement_with_its_values() {
    let server = SampleServer::default();
    let sent = "SELECT id FROM orders WHERE id > 5";
    let rows = (0..600).map(|n| vec![Some(n.to_string())]).collect();
    let rows = SampleRows::new(&[("id", ValueKind::Integer)], rows);
    let answer = SampleAnswer { results: vec![rows], ..SampleAnswer::default() };
    server.with(|state| state.answers.insert(sent.into(), answer));
    let mut app = with_text(&server, "SELECT 1; SELECT id FROM orders WHERE id > ?");
    app.keys("cmd-shift-enter");
    app.values_form();
    app.type_text("5");
    app.keys("enter");
    app.over();
    assert_eq!(app.rows(), Some(500));
    app.command("load all rows");
    app.asked("without a row limit");
    app.keys("enter");
    app.over();
    assert_eq!(app.rows(), Some(600));
    assert_eq!(ran(&server), ["SELECT 1", sent, sent]);
}
