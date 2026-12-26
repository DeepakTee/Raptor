//! Favorite queries: keeping, inserting, opening, changing and deleting them.

use gpui_kit::Entity;
use raptor_app::samples::SampleServer;
use raptor_ui::{backend::Backend, favorites::FavoriteForm, workspace::Sheet};

use crate::{
    connections::connected,
    support::{App, start},
};

const QUERY: &str = "SELECT id\nFROM orders\nWHERE id > 5";

impl App {
    fn favorite_form(&mut self) -> Option<Entity<FavoriteForm>> {
        self.view.read_with(self.cx, |view, _| match view.sheet() {
            Some(Sheet::Favorite(form)) => Some(form.clone()),
            _ => None,
        })
    }

    fn wait_favorite_form(&mut self) -> Entity<FavoriteForm> {
        self.wait("the form", |view, _| matches!(view.sheet(), Some(Sheet::Favorite(_))));
        self.draw();
        self.favorite_form().unwrap()
    }

    fn wait_saved(&mut self) {
        self.wait("the end of the form", |view, _| view.sheet().is_none());
        self.draw();
    }

    fn put_text(&mut self, text: &str, cursor: usize) {
        let editor = self.view.read_with(self.cx, |view, cx| view.editor(cx).unwrap());
        self.cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_all(text.into(), window, cx);
                editor.select(cursor..cursor, cx);
            });
            let focus = gpui_kit::Focusable::focus_handle(editor.read(cx), cx);
            focus.focus(window, cx);
        });
        self.idle();
    }

    fn idle(&mut self) {
        self.wait("answers", |_, cx| !Backend::of(cx).read(cx).is_busy());
        self.draw();
    }

    fn suggested(&mut self) -> Option<String> {
        self.view.read_with(self.cx, |view, cx| view.editor(cx)?.read(cx).suggestion())
    }

    fn pick(&mut self, command: &str) {
        self.keys("cmd-shift-p");
        self.type_text(command);
        self.keys("enter");
        self.wait("the list", |view, _| view.picker().is_some());
        self.draw();
    }
}

/// An app that has kept [`QUERY`] as `big`.
fn with_favorite() -> App {
    let mut app = start(tempfile::tempdir().unwrap());
    let text = format!("SELECT 1;\n{QUERY};\nSELECT 2");
    app.put_text(&text, 15);
    app.keys("cmd-d");
    let form = app.wait_favorite_form();
    let statement = form.read_with(app.cx, |form, cx| form.favorite(cx).statement);
    assert_eq!(statement, QUERY, "the statement at the cursor");
    app.type_text("Big orders");
    app.keys("tab");
    app.type_text("big");
    app.keys("enter");
    app.wait_saved();
    assert!(app.told().unwrap().contains("Type big"));
    assert_eq!(app.text(), text, "the tab stays as it was");
    app
}

#[test]
fn an_alias_becomes_the_whole_query() {
    let mut app = with_favorite();
    for before in ["", "SELECT 1;\n", "SELECT * FROM a\n\n"] {
        app.put_text(before, before.len());
        app.type_text("big");
        app.idle();
        assert_eq!(app.suggested().as_deref(), Some("Big orders"), "{before}");
        app.keys("tab");
        assert_eq!(app.text(), format!("{before}{QUERY}"));
        app.keys("cmd-z");
        assert_eq!(app.text(), format!("{before}big"), "one step undoes it");
    }
}

#[test]
fn the_list_finds_name_alias_and_text_and_opens_a_tab() {
    let mut app = with_favorite();
    app.keys("cmd-shift-d");
    app.wait("the list", |view, _| view.picker().is_some());
    for typed in ["orders big", "where"] {
        app.type_text(typed);
        assert_eq!(app.labels(), ["Big orders"], "{typed}");
        app.keys("cmd-a backspace");
    }
    app.type_text("nothing like it");
    assert_eq!(app.labels(), [""; 0]);
    app.keys("cmd-a backspace enter");
    app.wait("the tab", |view, cx| view.tabs().read(cx).titles().len() == 2);
    app.draw();
    assert_eq!(app.text(), QUERY);
}

#[test]
fn a_favorite_is_for_the_kind_of_database_of_its_tab() {
    let server = SampleServer::default();
    let mut app = connected(&server);
    app.put_text(QUERY, 0);
    app.keys("cmd-d");
    let form = app.wait_favorite_form();
    let engine = |app: &App| form.read_with(app.cx, |form, cx| form.favorite(cx).engine);
    assert_eq!(engine(&app).as_deref(), Some("mysql"));
    app.type_text("Big orders");
    app.keys("tab");
    app.type_text("big");
    // The first choice.
    app.keys("tab enter");
    assert_eq!(engine(&app), None);
    form.update(app.cx, |form, cx| form.choose_engine(Some("later".into()), cx));
    app.keys("cmd-s");
    app.wait_saved();
    app.pick("edit favorite");
    let notes = app.view.read_with(app.cx, |view, cx| view.picker().unwrap().read(cx).notes());
    assert_eq!(notes, ["big · later"]);
    app.keys("enter");
    let form = app.wait_favorite_form();
    let engine = form.read_with(app.cx, |form, cx| form.favorite(cx).engine);
    assert_eq!(engine.as_deref(), Some("later"), "an unknown one is kept");
}

#[test]
fn a_problem_is_shown_and_nothing_is_lost() {
    let mut app = with_favorite();
    app.put_text("SELECT 3", 0);
    app.keys("cmd-d");
    let form = app.wait_favorite_form();
    app.type_text("Other");
    app.keys("tab");
    app.type_text("BIG");
    app.keys("enter");
    app.idle();
    let problem = form.read_with(app.cx, |form, _| form.problem()).unwrap();
    assert!(problem.contains("has this alias"), "{problem}");
    // Another one does not open over it.
    app.keys("cmd-d");
    app.idle();
    assert_eq!(app.favorite_form(), Some(form));
    app.type_text("ger");
    app.keys("enter");
    app.wait_saved();
}

#[test]
fn a_favorite_can_be_changed_and_deleted() {
    let mut app = with_favorite();
    app.pick("edit favorite");
    app.keys("enter");
    let form = app.wait_favorite_form();
    let query = form.read_with(app.cx, |form, _| form.query().clone());
    let change = |app: &mut App, text: &str| {
        app.cx.update(|window, cx| {
            query.update(cx, |query, cx| query.replace_all(text.into(), window, cx));
        });
        app.idle();
    };
    change(&mut app, "SELECT 4");
    app.keys("escape");
    let (title, buttons) = app.question().expect("the change would be lost");
    assert!(title.contains("without saving"), "{title}");
    assert_eq!(buttons, ["Keep Editing", "Discard"]);
    app.keys("enter");
    assert!(app.favorite_form().is_some());
    app.keys("cmd-s");
    app.wait_saved();
    app.put_text("", 0);
    app.type_text("big");
    app.idle();
    app.keys("tab");
    assert_eq!(app.text(), "SELECT 4");

    app.pick("edit favorite");
    app.keys("enter");
    app.wait_favorite_form();
    app.keys("escape");
    assert!(app.question().is_none() && app.favorite_form().is_none(), "nothing has changed");
    app.pick("edit favorite");
    app.keys("enter");
    app.wait_favorite_form();
    // From the first field to the first button.
    app.keys("shift-tab shift-tab shift-tab enter");
    assert_eq!(app.question().unwrap().1, ["Cancel", "Delete"]);
    app.keys("right enter");
    app.settle();
    app.pick("edit favorite");
    assert_eq!(app.labels(), [""; 0]);
}

#[test]
fn shortcuts_in_the_form_do_not_reach_the_tab() {
    let server = SampleServer::default();
    let mut app = connected(&server);
    app.put_text(QUERY, 0);
    app.keys("cmd-d");
    let form = app.wait_favorite_form();
    let ran = |app: &App| app.path().join("data/history.jsonl").exists();
    let query = form.read_with(app.cx, |form, _| form.query().clone());
    app.cx.update(|window, cx| {
        let focus = gpui_kit::Focusable::focus_handle(query.read(cx), cx);
        focus.focus(window, cx);
    });
    app.keys("cmd-enter cmd-shift-enter");
    app.settle();
    let problem = form.read_with(app.cx, |form, _| form.problem()).unwrap();
    assert!(problem.contains("name is missing"), "{problem}");
    assert!(!ran(&app));
    // Escape closes the suggestions first, then the form.
    app.keys("cmd-a");
    app.type_text("SEL");
    app.idle();
    assert!(!query.read_with(app.cx, |query, _| query.suggestions()).is_empty());
    app.keys("escape");
    assert!(query.read_with(app.cx, |query, _| query.suggestions()).is_empty());
    assert!(app.question().is_none() && app.favorite_form().is_some());
}
