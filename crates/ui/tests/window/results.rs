//! Running statements and reading results, with a server in memory.

use std::time::Duration;

use gpui_kit::{ClipboardItem, Focusable as _, Modifiers, test::TestWindowExt as _};
use raptor_app::{
    Command, DbError, RunSummary, Stage, StopReason, TabId, ValueKind, Warning,
    samples::{SampleAnswer, SampleRows, SampleServer},
};
use raptor_ui::{backend::Backend, results::Place, status::Link, workspace::Workspace};

use crate::{
    connections::{connected, save},
    support::{App, start_with},
};

const QUERY: &str = "SELECT * FROM orders";

fn text(value: &str) -> Option<String> {
    Some(value.into())
}

/// `rows` rows with a number that goes down, a name and an empty or missing note.
pub(crate) fn orders(rows: usize) -> SampleRows {
    let columns =
        [("id", ValueKind::Integer), ("name", ValueKind::Text), ("note", ValueKind::Json)];
    let row = |ix: usize| {
        let note = [None, text(""), text("{\"a\":[1.0,2]}")][ix % 3].clone();
        vec![Some((rows - ix).to_string()), Some(format!("Example {ix}")), note]
    };
    SampleRows::new(&columns, (0..rows).map(row).collect())
}

pub(crate) fn answers(server: &SampleServer, statement: &str, answer: SampleAnswer) {
    server.with(|state| state.answers.insert(statement.into(), answer));
}

pub(crate) fn returning(rows: SampleRows) -> SampleAnswer {
    let summary = RunSummary { elapsed: Duration::from_millis(12), ..RunSummary::default() };
    SampleAnswer { results: vec![rows], summary, ..SampleAnswer::default() }
}

pub(crate) fn ran(server: &SampleServer) -> Vec<String> {
    server.with(|state| state.ran.clone())
}

/// An app with this text in the editor.
pub(crate) fn with_text(server: &SampleServer, text: &str) -> App {
    let mut app = connected(server);
    app.put(text);
    app
}

/// An app that shows the rows.
pub(crate) fn showing(rows: usize) -> App {
    let server = SampleServer::default();
    answers(&server, QUERY, returning(orders(rows)));
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-enter");
    app.over();
    app
}

impl App {
    pub(crate) fn put(&mut self, text: &str) {
        let editor = self.view.read_with(self.cx, |view, cx| view.editor(cx).unwrap());
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            editor.update(cx, |editor, cx| editor.replace_all(text, window, cx));
        });
        self.draw();
    }

    fn cursor_to(&mut self, at: usize) {
        let editor = self.view.read_with(self.cx, |view, cx| view.editor(cx).unwrap());
        editor.update(self.cx, |editor, cx| editor.select(at..at, cx));
    }

    pub(crate) fn look<T>(&mut self, look: impl FnOnce(&Workspace, &gpui_kit::App) -> T) -> T {
        self.view.read_with(self.cx, look)
    }

    fn tab(&mut self) -> TabId {
        self.look(|view, cx| view.tabs().read(cx).active().unwrap().id)
    }

    fn is_running(view: &Workspace, cx: &gpui_kit::App) -> bool {
        view.tabs()
            .read(cx)
            .active()
            .is_some_and(|tab| tab.running || view.results().read(cx).job(tab.id).is_some())
    }

    /// Waits until nothing runs in the tab in front.
    pub(crate) fn over(&mut self) {
        self.wait("the end of the run", |view, cx| !Self::is_running(view, cx));
        self.draw();
    }

    pub(crate) fn rows(&mut self) -> Option<usize> {
        self.look(|view, cx| Some(view.results().read(cx).grid()?.read(cx).rows(cx)))
    }

    pub(crate) fn cell(&mut self, row: usize, column: usize) -> String {
        self.look(|view, cx| {
            let grid = view.results().read(cx).grid().expect("a grid").read(cx);
            grid.text(row, column, cx).expect("a cell")
        })
    }

    pub(crate) fn place(&mut self) -> Option<Place> {
        self.look(|view, cx| view.results().read(cx).grid()?.read(cx).place(cx))
    }

    pub(crate) fn sentence(&mut self) -> String {
        self.look(|view, _| view.status().result.to_string())
    }

    pub(crate) fn messages(&mut self) -> String {
        self.look(|view, cx| view.results().read(cx).messages())
    }

    pub(crate) fn copied(&mut self, keys: &str) -> String {
        self.cx.write_to_clipboard(ClipboardItem::new_string("nothing".into()));
        self.keys(keys);
        let mut found = String::new();
        crate::support::wait(self.cx, "the clipboard", |cx| {
            found = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
            found != "nothing"
        });
        found
    }

    /// Chooses a command from the palette, as a user without a mouse does.
    pub(crate) fn command(&mut self, name: &str) {
        self.keys("cmd-shift-p");
        self.type_text(name);
        self.keys("enter");
        self.draw();
    }

    pub(crate) fn asked(&mut self, title: &str) {
        self.wait("a question", |view, cx| {
            view.dialog().is_some_and(|d| d.read(cx).title().contains(title))
        });
        self.draw();
    }
}

#[test]
fn a_run_shows_its_rows() {
    let mut app = showing(3);
    assert_eq!(app.rows(), Some(3));
    assert_eq!(app.sentence(), "3 rows, 12 ms");
    assert_eq!([0, 1, 2].map(|column| app.cell(0, column)), ["3", "Example 0", "NULL"]);
    assert_eq!(app.cell(1, 2), "", "an empty text is not NULL");
    assert_eq!(app.look(|view, cx| view.results().read(cx).count()), 1);
}

#[test]
fn rows_appear_while_the_query_runs() {
    let server = SampleServer::default();
    let (open, gate) = async_channel::bounded(1);
    answers(&server, QUERY, SampleAnswer { gate: Some(gate), ..returning(orders(5)) });
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-enter");
    app.wait("rows", |view, cx| {
        view.results().read(cx).grid().is_some_and(|grid| grid.read(cx).rows(cx) == 5)
    });
    assert!(app.look(App::is_running));
    assert!(app.sentence().starts_with("Running… 5 rows"), "{}", app.sentence());
    app.keys("cmd-enter");
    assert!(app.told().unwrap().contains("still running"), "one at a time");
    open.close();
    app.over();
    assert_eq!(app.sentence(), "5 rows, 12 ms");
    assert_eq!(ran(&server).len(), 1);
}

#[test]
fn a_run_can_be_cancelled() {
    let server = SampleServer::default();
    let (_open, gate) = async_channel::bounded(1);
    answers(&server, QUERY, SampleAnswer { gate: Some(gate), ..returning(orders(5)) });
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-enter");
    app.wait("rows", |view, cx| view.results().read(cx).grid().is_some());
    app.keys("cmd-.");
    app.over();
    assert_eq!(app.sentence(), "5 rows, incomplete", "what came is still there");
    assert!(app.messages().contains("Cancelled."));
}

#[test]
fn what_runs_is_marked_for_a_moment() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "SELECT 1;\nSELECT 2;");
    app.cursor_to(12);
    let marked = |view: &Workspace, cx: &gpui_kit::App| view.editor(cx).unwrap().read(cx).marked();
    app.keys("cmd-enter");
    app.wait("the mark", move |view, cx| marked(view, cx) == Some(10..18));
    app.over();
    assert_eq!(ran(&server), ["SELECT 2"], "only the statement at the cursor");
    app.wait("the end of the mark", move |view, cx| marked(view, cx).is_none());
}

#[test]
fn a_selection_and_the_whole_file() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "SELECT 1;\nSELECT 2;\nSELECT 3");
    let editor = app.look(|view, cx| view.editor(cx).unwrap());
    editor.update(app.cx, |editor, cx| editor.select(0..18, cx));
    app.keys("cmd-enter");
    app.over();
    assert_eq!(ran(&server), ["SELECT 1", "SELECT 2"]);
    app.keys("cmd-shift-enter");
    app.over();
    assert_eq!(ran(&server)[2..], ["SELECT 1", "SELECT 2", "SELECT 3"]);
}

#[test]
fn statements_without_rows_say_what_they_changed() {
    let server = SampleServer::default();
    let warning = Warning { code: "1265".into(), message: "Data truncated".into() };
    let summary = RunSummary {
        affected_rows: 1234,
        warnings: vec![warning],
        elapsed: Duration::from_millis(7),
        ..RunSummary::default()
    };
    let update = "UPDATE orders SET paid = 1 WHERE id > 5";
    answers(&server, update, SampleAnswer { summary, ..SampleAnswer::default() });
    answers(&server, QUERY, returning(orders(2)));
    let mut app = with_text(&server, &format!("{update};\n{QUERY}"));
    app.cursor_to(0);
    app.keys("cmd-enter");
    app.over();
    assert_eq!(app.rows(), None);
    assert_eq!(app.sentence(), "1,234 rows affected, 7 ms");
    let messages = format!("{update}\n1,234 rows affected, 7 ms\nWarning 1265: Data truncated\n");
    assert_eq!(app.messages(), messages);
    assert_eq!(app.copied("cmd-3 cmd-c"), messages);

    app.keys("cmd-shift-enter");
    app.over();
    assert_eq!(app.rows(), Some(2), "rows matter more than counts");
    app.keys("cmd-3 cmd-alt-]");
    assert_eq!(app.rows(), None, "the messages come after the results");
    app.keys("cmd-alt-]");
    assert_eq!(app.rows(), Some(2));
}

#[test]
fn an_error_is_shown_and_underlined() {
    let server = SampleServer::default();
    let text = "SELECT 1;\nSELECT nme FROM orders;\nSELECT 3";
    let mut error = DbError::new(Stage::Statement, "Unknown column 'nme' in 'field list'");
    (error.code, error.position) = (Some("1054".into()), Some(7));
    let answer = SampleAnswer { error: Some(error), ..SampleAnswer::default() };
    answers(&server, "SELECT nme FROM orders", answer);
    let mut app = with_text(&server, text);
    app.keys("cmd-shift-enter");
    app.over();
    assert!(app.messages().contains("Error 1054: Unknown column 'nme'"), "{}", app.messages());
    assert_eq!(ran(&server).len(), 2, "stops at the first error");
    let failure =
        |view: &Workspace, cx: &gpui_kit::App| view.editor(cx)?.read(cx).failure().cloned();
    let (span, _) = app.look(failure).unwrap();
    assert_eq!(&text[span.range()], "nme");
    app.cursor_to(19);
    app.keys("cmd-2");
    app.type_text("a");
    assert_eq!(app.look(failure), None, "the user is at it");
}

#[test]
fn a_run_that_never_began_keeps_the_last_results() {
    let mut app = showing(3);
    app.put("-- nothing");
    app.keys("cmd-enter");
    app.over();
    assert_eq!(app.told().unwrap(), "There is no statement here.");
    assert_eq!(app.rows(), Some(3));
}

#[test]
fn the_keyboard_moves_and_selects() {
    let mut app = showing(100);
    app.keys("cmd-3 down down right");
    assert_eq!(app.place(), Some(Place { row: 1, column: 1 }));
    assert_eq!(app.copied("cmd-c"), "Example 1");
    assert_eq!(app.copied("shift-down shift-left cmd-c"), "99\tExample 1\n98\tExample 2\n");
    assert_eq!(app.copied("down shift-space cmd-c"), "97\tExample 3\t\n");
    app.keys("cmd-down");
    assert_eq!(app.place(), Some(Place { row: 99, column: 0 }));
    app.keys("pageup end");
    let Place { row, column } = app.place().unwrap();
    assert!(row < 98 && column == 2, "{row} {column}");
    app.keys("cmd-a");
    assert_eq!(app.copied("cmd-c").lines().count(), 100);
    app.keys("escape");
    let in_editor = app.view.update_in(app.cx, |view, window, cx| {
        view.editor(cx).unwrap().focus_handle(cx).contains_focused(window, cx)
    });
    assert!(in_editor);
}

#[test]
fn cells_are_copied_in_other_formats() {
    let mut app = showing(3);
    app.keys("cmd-3 down shift-right");
    app.command("copy as csv");
    app.settle();
    assert_eq!(app.copied("cmd-c"), "3\tExample 0\n");
    app.cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    app.command("copy as csv");
    app.settle();
    let clip = |app: &mut App| app.cx.read_from_clipboard().unwrap().text().unwrap();
    assert_eq!(clip(&mut app).replace('\r', ""), "id,name\n3,Example 0\n");
    app.command("copy as insert");
    app.settle();
    assert_eq!(clip(&mut app).trim(), "INSERT INTO orders (id, name) VALUES\n  (3, 'Example 0');");
}

#[test]
fn the_loaded_rows_can_be_sorted() {
    let mut app = showing(30);
    app.keys("cmd-3 down");
    let sorted = |view: &Workspace, cx: &gpui_kit::App| {
        view.results().read(cx).grid().unwrap().read(cx).sort(cx).map(|sort| sort.descending)
    };
    app.command("sort by column");
    app.wait("the order", move |view, cx| sorted(view, cx) == Some(false));
    assert_eq!([0, 1, 29].map(|row| app.cell(row, 0)), ["1", "2", "30"]);
    assert_eq!(app.copied("cmd-c"), "1", "copies what is shown");
    app.command("sort by column");
    app.wait("the other order", move |view, cx| sorted(view, cx) == Some(true));
    assert_eq!(app.cell(0, 0), "30");
    app.command("sort by column");
    app.wait("the server's order", move |view, cx| sorted(view, cx).is_none());
    assert_eq!(app.cell(0, 1), "Example 0");
}

#[test]
fn a_whole_value_opens_beside_the_grid() {
    let mut app = showing(5);
    app.keys("cmd-3 down end space");
    let value = |view: &Workspace, cx: &gpui_kit::App| -> Option<Vec<String>> {
        let value = view.results().read(cx).value()?.read(cx);
        Some(value.lines().iter().map(ToString::to_string).collect())
    };
    app.wait("the value", move |view, cx| value(view, cx).is_some_and(|lines| lines == ["NULL"]));
    app.keys("down down");
    app.wait("JSON", move |view, cx| value(view, cx).is_some_and(|lines| lines.len() == 6));
    let lines = app.look(value).unwrap();
    assert_eq!(lines[2], "    1.0,", "indented, with the number as it was");
    assert_eq!(app.copied("cmd-c"), "{\"a\":[1.0,2]}", "copies the value itself");
    app.keys("escape");
    assert_eq!(app.look(value), None);
    app.keys("up");
    assert_eq!(app.place(), Some(Place { row: 1, column: 2 }), "the grid still has the focus");
}

#[test]
fn a_limited_result_can_be_loaded_whole() {
    let server = SampleServer::default();
    answers(&server, QUERY, returning(orders(700)));
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-enter");
    app.over();
    assert_eq!((app.rows(), app.sentence()), (Some(500), "500 rows, limit reached, 12 ms".into()));
    app.put("SELECT something else");
    app.command("load all rows");
    app.asked("runs the statement again");
    app.keys("escape");
    assert_eq!(ran(&server).len(), 1);
    app.command("load all rows");
    app.asked("runs the statement again");
    app.keys("enter");
    app.wait("all rows", |view, cx| {
        view.results().read(cx).grid().is_some_and(|grid| grid.read(cx).rows(cx) == 700)
    });
    app.over();
    assert_eq!(ran(&server), [QUERY, QUERY], "the statement of the result, not the new text");
    app.command("load all rows");
    assert!(app.told().unwrap().contains("no more rows"));

    app.put(QUERY);
    app.command("row limit");
    assert_eq!(app.labels().last().unwrap(), "No limit");
    app.type_text("100 rows");
    app.keys("enter cmd-enter");
    app.over();
    assert_eq!(app.rows(), Some(100));
}

#[test]
fn a_write_to_every_row_needs_a_yes() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "DELETE FROM orders");
    app.keys("cmd-enter");
    app.asked("changes every row");
    assert_eq!(app.question().unwrap().1, ["Cancel", "Run Anyway"]);
    app.keys("enter");
    app.over();
    assert!(ran(&server).is_empty(), "Enter does no harm");
    app.keys("cmd-enter");
    app.asked("changes every row");
    app.keys("right enter");
    app.wait("the statement", |view, cx| !view.results().read(cx).messages().is_empty());
    app.over();
    assert_eq!(ran(&server), ["DELETE FROM orders"]);
}

#[test]
fn a_statement_that_does_not_stop_can_be_left_alone() {
    let server = SampleServer::default();
    let (_open, gate) = async_channel::bounded(1);
    answers(&server, QUERY, SampleAnswer { gate: Some(gate), ..returning(orders(1)) });
    server.with(|state| state.stubborn = true);
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-enter");
    app.wait("rows", |view, cx| view.results().read(cx).grid().is_some());
    app.keys("cmd-.");
    app.asked("has not stopped");
    app.keys("enter");
    assert!(app.look(App::is_running), "keeps waiting");
    app.keys("cmd-.");
    app.asked("has not stopped");
    app.keys("right enter");
    app.over();
    assert_eq!(app.sentence(), "1 row, incomplete");
}

#[test]
fn results_that_fill_the_memory_ask_first() {
    let server = SampleServer::default();
    let answer = SampleAnswer { results: vec![orders(1), orders(2)], ..SampleAnswer::default() };
    answers(&server, QUERY, answer);
    let root = tempfile::tempdir().unwrap();
    let mut setup = server.setup(root.path()).unwrap();
    setup.timing.results = 1;
    let mut app = start_with(root, setup);
    let id = save(&mut app, "local-dev");
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    app.wait_for(&Link::On);
    app.put(QUERY);
    app.keys("cmd-enter");
    app.asked("a lot of memory");
    app.keys("right enter");
    app.over();
    assert_eq!(app.look(|view, cx| view.results().read(cx).count()), 2);
}

#[test]
fn a_read_only_connection_runs_no_writes() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "INSERT INTO orders VALUES (1)");
    let mut profile = app.look(|view, _| view.status().profile.clone().unwrap());
    profile.read_only = true;
    let command = Command::SaveProfile { profile: Box::new(profile), secrets: Vec::new() };
    app.cx.update(|_, cx| Backend::send(cx, command, |_, _| {}));
    app.settle();
    app.keys("cmd-enter");
    app.over();
    assert!(app.told().unwrap().contains("read-only"), "{:?}", app.told());
    assert!(ran(&server).is_empty());
}

#[test]
fn closing_a_running_tab_asks() {
    let server = SampleServer::default();
    let (_open, gate) = async_channel::bounded(1);
    answers(&server, QUERY, SampleAnswer { gate: Some(gate), ..SampleAnswer::default() });
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-enter cmd-w");
    app.asked("still running");
    app.keys("right enter");
    app.wait("another tab", |view, cx| view.editor(cx).is_some() && !App::is_running(view, cx));
    assert_eq!(app.text(), "");
}

#[test]
fn the_mouse_selects_and_sorts() {
    let mut app = showing(9);
    let cell = |row: u64, column: u64| ("table-cell", row << 32 | column);
    app.cx.update(|window, cx| window.click(cell(1, 1), cx));
    assert_eq!(app.place(), Some(Place { row: 1, column: 0 }));
    app.cx.update(|window, cx| window.click_with_modifiers(cell(2, 2), Modifiers::shift(), cx));
    assert_eq!(app.copied("cmd-c"), "8\tExample 1\n7\tExample 2\n");
    app.cx.update(|window, cx| window.drag_to(cell(3, 1), cell(4, 1), cx));
    assert_eq!(app.copied("cmd-c"), "6\n5\n");
    app.cx.update(|window, cx| window.click(cell(5, 0), cx));
    assert_eq!(app.copied("cmd-c"), "4\tExample 5\t\"{\"\"a\"\":[1.0,2]}\"\n", "the row");
    app.cx.update(|window, cx| window.click(("col-header", 1usize), cx));
    app.wait("the order", |view, cx| {
        view.results().read(cx).grid().unwrap().read(cx).sort(cx).is_some()
    });
    assert_eq!(app.cell(0, 0), "1");
    app.cx.update(|window, cx| window.double_click(cell(0, 3), cx));
    app.wait("the value", |view, cx| view.results().read(cx).value().is_some());
    app.cx.update(|window, cx| window.click("close-value", cx));
    assert!(app.look(|view, cx| view.results().read(cx).value().is_none()));
    app.cx.update(|window, cx| window.click("run", cx));
    app.over();
    assert_eq!(app.cell(0, 0), "9", "a new result");
}

#[test]
fn closing_a_tab_asks_about_its_transaction() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "BEGIN");
    app.keys("cmd-enter");
    app.over();
    assert!(app.look(|view, _| view.status().transaction));
    app.keys("cmd-w");
    app.asked("open transaction");
    app.keys("escape");
    assert_eq!(app.titles().len(), 1);
    app.put("COMMIT");
    app.keys("cmd-enter");
    app.over();
    assert!(!app.look(|view, _| view.status().transaction));
    let tab = app.tab();
    app.keys("cmd-w");
    app.wait("another tab", move |view, cx| {
        view.tabs().read(cx).active().is_some_and(|front| front.id != tab)
    });
    assert!(app.question().is_none());
}

#[test]
fn changing_the_connection_asks_about_the_transaction() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "BEGIN");
    save(&mut app, "other");
    app.keys("cmd-enter");
    app.over();
    let name = |view: &Workspace| view.status().profile.as_ref().unwrap().name.clone();
    for (keys, expected) in [("enter", "local-dev"), ("right enter", "other")] {
        app.keys("cmd-k");
        app.type_text("other");
        app.keys("enter");
        app.asked("not finished");
        app.keys(keys);
        app.draw();
        assert_eq!(app.look(|view, _| name(view)), expected);
    }
    app.wait("the end of the session", |view, _| !view.status().transaction);
}

#[test]
fn disconnecting_and_quitting_ask_about_transactions() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "BEGIN");
    app.keys("cmd-enter");
    app.over();
    app.keys("cmd-q cmd-q");
    app.asked("not finished");
    assert_eq!(app.question().unwrap().1, ["Cancel", "Quit"]);
    app.keys("escape");
    assert!(app.question().is_none(), "asks once");
    app.command("disconnect");
    app.asked("not finished");
    app.keys("right enter");
    app.wait("the end", |view, _| view.status().link == Link::Off && !view.status().transaction);
}

#[test]
fn a_tab_follows_its_session_to_another_schema() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "USE billing");
    app.keys("cmd-enter");
    app.over();
    app.wait("the schema", |view, _| view.status().schema.as_deref() == Some("billing"));
}

#[test]
fn each_tab_has_its_own_results() {
    let mut app = showing(3);
    let first = app.tab();
    app.keys("cmd-t");
    app.wait("a tab", move |view, cx| view.tabs().read(cx).active().unwrap().id != first);
    app.draw();
    assert_eq!((app.rows(), app.sentence()), (None, String::new()));
    app.keys("ctrl-tab");
    assert_eq!(app.rows(), Some(3));
    app.command("close result");
    assert_eq!(app.rows(), None);
}

#[test]
fn stop_reasons_are_part_of_the_sentence() {
    let server = SampleServer::default();
    let summary = RunSummary { stopped: StopReason::Complete, ..RunSummary::default() };
    let answer =
        SampleAnswer { results: vec![orders(1), orders(2)], summary, ..SampleAnswer::default() };
    answers(&server, "CALL close_order(1)", answer);
    let mut app = with_text(&server, "CALL close_order(1)");
    app.keys("cmd-enter");
    app.over();
    assert_eq!(app.look(|view, cx| view.results().read(cx).count()), 2);
    assert_eq!(app.sentence(), "1 row, 0 ms");
    app.keys("cmd-3 cmd-alt-]");
    assert_eq!(app.sentence(), "2 rows, 0 ms");
}

impl App {
    /// Chooses a line of the open list, and returns what is copied then.
    pub(crate) fn copied_as(&mut self, format: &str) -> String {
        self.wait("the formats", |view, _| view.picker().is_some());
        self.type_text(format);
        self.copied("enter").replace('\r', "")
    }
}

#[test]
fn a_format_can_be_chosen_for_some_cells_or_all() {
    let mut app = showing(2);
    app.keys("cmd-3 down shift-right cmd-shift-c");
    assert_eq!(app.labels().len(), 7);
    assert_eq!(app.copied_as("csv without"), "2,Example 0\n");
    app.keys("cmd-shift-c");
    assert_eq!(app.labels()[0], "CSV without column names", "the last one comes first");
    assert_eq!(app.copied_as("tsv with column"), "id\tname\n2\tExample 0\n");
    app.keys("cmd-shift-c");
    assert_eq!(app.copied_as("json"), "[\n  {\"id\": 2, \"name\": \"Example 0\"}\n]\n");
    app.command("copy whole result as");
    let table = "| id | name | note |\n| ---: | --- | --- |\n| 2 | Example 0 | NULL |\n\
                 | 1 | Example 1 |  |\n";
    assert_eq!(app.copied_as("markdown"), table);
    assert_eq!(app.told(), None);
    // Cmd+C stays as it was.
    assert_eq!(app.copied("cmd-c"), "2\tExample 0\n");
}

#[test]
fn copying_all_of_a_limited_result_says_so() {
    let mut app = showing(501);
    app.command("copy whole result as");
    assert_eq!(app.copied_as("csv with column").lines().count(), 501);
    assert!(app.told().unwrap().contains("may return more"));
}

#[test]
fn a_statement_from_the_history_opens_in_a_new_tab() {
    let server = SampleServer::default();
    let first = "SELECT *\nFROM orders\nWHERE note = 'Special'";
    answers(&server, first, returning(orders(3)));
    let mut app = with_text(&server, first);
    app.keys("cmd-enter");
    app.over();
    app.put("SELECT 2");
    for _ in 0..2 {
        app.keys("cmd-enter");
        app.over();
    }
    app.keys("cmd-y");
    app.wait("the history", |view, _| view.picker().is_some());
    app.draw();
    let one_line = "SELECT * FROM orders WHERE note = 'Special'";
    assert_eq!(app.labels(), ["SELECT 2", one_line], "repeats are listed once");
    app.type_text("special ORDERS local-dev");
    assert_eq!(app.labels(), [one_line]);
    let facts = app.look(|view, cx| view.picker().unwrap().read(cx).selected_facts().unwrap());
    assert!(facts.starts_with("Took 12 ms · first result after "), "{facts}");
    assert!(
        facts.contains(" · reading rows ") && facts.ends_with("bytes · schema shop"),
        "{facts}"
    );
    app.keys("enter");
    app.wait("the tab", |view, cx| view.tabs().read(cx).titles().len() == 2);
    app.draw();
    assert_eq!(app.text(), first);
    let schema = app.look(|view, cx| view.tabs().read(cx).active().unwrap().schema.clone());
    assert_eq!(schema.as_deref(), Some("shop"));
    assert_eq!(ran(&server).len(), 3, "nothing runs by itself");
    // The text is kept like any other.
    app.settle();
    let folder = app.path().join("data/scratch");
    let files = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path());
    let kept = files.filter_map(|file| std::fs::read_to_string(file).ok()).any(|t| t == first);
    assert!(kept);

    app.command("clear query history");
    let (_, buttons) = app.question().unwrap();
    assert_eq!(buttons, ["Cancel", "Clear History"]);
    app.keys("right enter");
    app.settle();
    app.keys("cmd-y");
    app.wait("the history", |view, _| view.picker().is_some());
    assert_eq!(app.labels(), [""; 0]);
}

impl App {
    fn caption(&mut self) -> Option<(String, String)> {
        let caption = self.look(|view, cx| view.results().read(cx).caption(cx));
        caption.map(|(when, statement)| (when.to_string(), statement.to_string()))
    }

    fn results(&mut self) -> usize {
        self.look(|view, cx| view.results().read(cx).count())
    }

    fn run(&mut self, text: &str) {
        self.put(text);
        self.keys("cmd-enter");
        self.over();
    }
}

#[test]
fn a_pinned_result_stays_beside_the_next_one() {
    let server = SampleServer::default();
    answers(&server, "SELECT 1", returning(orders(1)));
    answers(&server, "SELECT 2", returning(orders(2)));
    let mut app = with_text(&server, "SELECT 1");
    app.run("SELECT 1");
    assert_eq!(app.caption(), None);
    app.keys("cmd-3 down");
    app.command("sort by column");
    app.settle();
    app.keys("cmd-alt-p");
    let (when, statement) = app.caption().unwrap();
    assert!(when.starts_with("Pinned, run at "), "{when}");
    assert_eq!(statement, "SELECT 1");

    app.run("SELECT 2");
    assert_eq!((app.results(), app.rows(), app.caption()), (2, Some(2), None), "the new one");
    app.keys("cmd-alt-[");
    assert_eq!((app.rows(), app.sentence()), (Some(1), "1 row, 12 ms".into()));
    assert_eq!(app.caption().unwrap().1, "SELECT 1");
    let sorted = |view: &Workspace, cx: &gpui_kit::App| {
        view.results().read(cx).grid().unwrap().read(cx).sort(cx).is_some()
    };
    assert!(app.look(sorted), "with its order");

    // A run without rows, one that fails and one that never begins leave it alone.
    app.run("UPDATE orders SET a = 1 WHERE b");
    assert_eq!((app.results(), app.rows()), (1, None), "its message is in front");
    let error = DbError::new(Stage::Statement, "no");
    answers(&server, "SELECT no", SampleAnswer { error: Some(error), ..SampleAnswer::default() });
    app.run("SELECT no");
    assert_eq!((app.results(), app.rows()), (1, None));
    app.run("-- nothing");
    assert_eq!(app.results(), 1);

    // No longer pinned, it stays until the next run.
    app.keys("cmd-alt-]");
    assert_eq!(app.rows(), Some(1));
    app.keys("cmd-alt-p");
    assert!(app.caption().unwrap().0.starts_with("Run at "), "it is still not the last run");
    app.run("SELECT 2");
    assert_eq!((app.results(), app.rows()), (1, Some(2)));
}

#[test]
fn pins_end_with_their_tab_or_when_they_are_closed() {
    let mut app = showing(3);
    let service = app.cx.update(|_, cx| Backend::service(cx));
    let handle = |app: &mut App| {
        app.look(|view, cx| view.results().read(cx).grid().unwrap().read(cx).handle())
    };
    let first = handle(&mut app);
    app.keys("cmd-alt-p");
    app.run(QUERY);
    let second = handle(&mut app);
    app.keys("cmd-alt-p");
    app.run(QUERY);
    assert_eq!(app.results(), 3);
    assert_eq!(app.look(|view, cx| view.results().read(cx).pinned(cx).len()), 2);
    app.keys("cmd-3 cmd-alt-]");
    assert_eq!(handle(&mut app), first, "pins come first, the oldest before the others");
    app.command("close result");
    app.settle();
    assert_eq!(app.results(), 2);
    assert!(service.result(first).is_none());
    assert!(service.result(second).is_some());
    app.keys("cmd-w");
    app.settle();
    assert!(service.result(second).is_none());
}

#[test]
fn the_question_about_memory_names_the_pins() {
    let server = SampleServer::default();
    let root = tempfile::tempdir().unwrap();
    let mut setup = server.setup(root.path()).unwrap();
    setup.timing.results = 100_000;
    answers(&server, "SELECT * FROM big", returning(orders(400)));
    answers(&server, "SELECT more", returning(orders(400)));
    let mut app = start_with(root, setup);
    let id = save(&mut app, "local-dev");
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    app.wait_for(&Link::On);
    app.run("SELECT * FROM big");
    let asked = |view: &Workspace, _: &gpui_kit::App| view.dialog().is_some();
    while !app.look(asked) {
        app.keys("cmd-alt-p");
        app.put("SELECT more");
        app.keys("cmd-enter");
        app.wait("the end or a question", move |view, cx| {
            asked(view, cx) || !App::is_running(view, cx)
        });
        app.draw();
    }
    let before = app.look(|view, cx| view.results().read(cx).pinned(cx).len());
    let lines = app.look(|view, cx| view.dialog().unwrap().read(cx).lines().join("\n"));
    assert!(lines.contains("pinned result") && lines.contains("SELECT more"), "{lines}");
    app.keys("enter");
    app.over();
    let after = app.look(|view, cx| view.results().read(cx).pinned(cx).len());
    assert_eq!(before, after, "nothing is freed without asking");
}

#[test]
fn a_result_is_exported_in_a_format_to_choose() {
    let mut app = showing(2);
    let folder = tempfile::tempdir().unwrap();
    for (choice, name, start) in [
        ("json", "result.json", "[\n  {\"id\": 2"),
        ("tsv without", "result.tsv", "2\tExample 0\t\n"),
        ("insert", "result.sql", "INSERT INTO orders (id, name, note) VALUES\n"),
    ] {
        app.command("export as");
        app.wait("the formats", |view, _| view.picker().is_some());
        app.type_text(choice);
        app.keys("enter");
        assert!(app.cx.did_prompt_for_new_path());
        let path = folder.path().join(name);
        let chosen = path.clone();
        app.cx.simulate_new_path_selection(move |_| Some(chosen));
        app.settle();
        app.wait("the file", move |_, _| path.exists());
        let text = std::fs::read_to_string(folder.path().join(name)).unwrap();
        assert!(text.starts_with(start), "{text}");
        assert_eq!(app.told().unwrap(), format!("2 rows written to {name}."));
    }
    app.command("export as");
    app.wait("the formats", |view, _| view.picker().is_some());
    assert_eq!(app.labels()[0], "INSERT statements", "the last one comes first");
}

#[test]
fn the_statement_of_a_result_opens_in_a_tab() {
    let mut app = showing(2);
    app.put("something else");
    app.command("open statement of result");
    app.wait("the tab", |view, cx| view.tabs().read(cx).titles().len() == 2);
    app.draw();
    assert_eq!(app.text(), QUERY);
}

#[test]
fn all_rows_are_loaded_from_the_schema_of_the_result() {
    let server = SampleServer::default();
    answers(&server, QUERY, returning(orders(700)));
    let mut app = with_text(&server, &format!("USE billing; {QUERY}; USE shop"));
    app.keys("cmd-shift-enter");
    app.over();
    app.command("load all rows");
    app.asked("runs the statement again");
    app.keys("enter");
    app.wait("all rows", |view, cx| {
        view.results().read(cx).grid().is_some_and(|grid| grid.read(cx).rows(cx) == 700)
    });
    app.over();
    let last = server.with(|state| (state.ran.pop().unwrap(), state.ran_in.pop().unwrap()));
    assert_eq!(last, (QUERY.into(), Some("billing".into())));
    // The tab itself has not moved, so the next statement runs where the user is.
    assert_eq!(app.look(|view, _| view.status().schema.clone()).as_deref(), Some("shop"));
    app.put("SELECT 1");
    app.keys("cmd-enter");
    app.over();
    assert_eq!(server.with(|state| state.ran_in.pop()), Some(Some("shop".into())));
}

#[test]
fn the_statement_of_a_result_opens_in_its_schema() {
    let server = SampleServer::default();
    answers(&server, QUERY, returning(orders(2)));
    let mut app = with_text(&server, &format!("USE billing; {QUERY}; USE shop"));
    app.keys("cmd-shift-enter");
    app.over();
    app.command("open statement of result");
    app.wait("the tab", |view, cx| view.tabs().read(cx).titles().len() == 2);
    app.wait("the schema", |view, _| view.status().schema.as_deref() == Some("billing"));
}

#[test]
fn a_tab_forgets_a_schema_that_it_has_dropped() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "USE billing");
    app.keys("cmd-enter");
    app.over();
    app.wait("the schema", |view, _| view.status().schema.as_deref() == Some("billing"));
    app.put("DROP DATABASE billing");
    app.keys("cmd-enter");
    app.over();
    let schema = app.look(|view, cx| view.tabs().read(cx).active().unwrap().schema.clone());
    assert_eq!(schema, None);
    app.put("CREATE DATABASE billing");
    app.keys("cmd-enter");
    app.over();
    assert_eq!(server.with(|state| state.ran_in.pop()), Some(None), "nothing was switched");
}

#[test]
fn a_cancel_that_did_not_reach_the_server_is_sent_again() {
    let server = SampleServer::default();
    let (_open, gate) = async_channel::bounded(1);
    answers(&server, QUERY, SampleAnswer { gate: Some(gate), ..returning(orders(1)) });
    let full = DbError::new(Stage::DatabaseLogin, "Too many connections");
    server.with(|state| state.cancel_failures.push_back(full));
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-enter");
    app.wait("rows", |view, cx| view.results().read(cx).grid().is_some());
    app.keys("cmd-.");
    app.asked("has not stopped");
    app.keys("enter");
    assert!(app.look(App::is_running), "keeps waiting");
    app.keys("cmd-.");
    app.over();
    assert_eq!(app.question(), None);
}
