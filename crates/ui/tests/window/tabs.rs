//! Tabs with the keyboard, the dialogs, and what is left after the end.

use std::{fs, path::PathBuf};

use gpui_kit::{ExternalPaths, FileDropEvent, PlatformInput, point, px};
use raptor_app::{Actor, Command, EventKind, FileCommand, Limits, Request, Service as _};
use raptor_ui::{backend::Backend, tabs::TabStrip};

use crate::support::{App, start};

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// Lets the app run on the same folder again, as after a crash.
fn restart(app: App) -> App {
    let App { root, view, cx } = app;
    drop(view);
    // `quit` of the test context would free the context itself.
    let (running, service) = (cx.app.clone(), cx.update(|_, cx| Backend::service(cx)));
    running.borrow_mut().shutdown();
    // Time in a test does not pass while the last texts are written. The thread
    // for files works in order, so once it answers, they are on the disk.
    let events = service.events();
    let command = Command::File(FileCommand::ListClosed);
    let request = Request { actor: Actor::User, command, limits: Limits::default() };
    let last = service.submit(request);
    while events
        .next_blocking()
        .is_some_and(|event| event.job != last || !matches!(event.kind, EventKind::Finished { .. }))
    {
    }
    start(root)
}

fn open(app: &mut App, path: PathBuf) {
    let tabs = app.view.read_with(app.cx, |view, _| view.tabs().clone());
    app.cx.update(|_, cx| TabStrip::open_files(&tabs, vec![path], cx));
    app.settle();
}

#[test]
fn tabs_work_with_the_keyboard() {
    let mut app = start(folder());
    app.type_text("first");
    app.keys("cmd-t");
    app.settle();
    app.type_text("second");
    assert_eq!(app.titles(), ["query-1.sql", "query-2.sql"]);
    app.keys("ctrl-tab");
    assert_eq!(app.text(), "first");
    app.type_text("!");
    assert_eq!(app.text(), "first!", "the focus goes along");
    app.keys("cmd-w");
    app.settle();
    assert_eq!(app.titles(), ["query-2.sql"]);
    app.keys("cmd-shift-t");
    app.settle();
    assert_eq!(app.text(), "first!");
    app.keys("cmd-w");
    app.settle();
    app.keys("cmd-shift-p");
    app.type_text("closed queries");
    app.keys("enter");
    app.wait("the list", |view, _| view.picker().is_some());
    app.keys("enter");
    app.settle();
    assert_eq!(app.text(), "first!");
}

#[test]
fn files_open_save_and_ask() {
    let user = folder();
    let path = user.path().join("a.sql");
    fs::write(&path, "one").unwrap();
    let mut app = start(folder());
    app.keys("cmd-o");
    assert!(app.cx.did_prompt_for_paths());
    let chosen = path.clone();
    app.cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories);
        Some(vec![chosen])
    });
    app.settle();
    assert_eq!(app.text(), "one");
    app.keys("cmd-right");
    app.type_text(" two");
    app.keys("cmd-w");
    let (title, buttons) = app.question().unwrap();
    assert_eq!(title, "Save the changes to a.sql?");
    assert_eq!(buttons, ["Save", "Don't Save", "Cancel"]);
    app.type_text("x");
    assert_eq!(app.text(), "one two", "keys do not reach the editor");
    app.keys("escape");
    assert_eq!(app.question(), None);
    app.type_text("!");
    app.keys("cmd-s");
    app.settle();
    assert_eq!(fs::read_to_string(&path).unwrap(), "one two!");
    app.type_text("?");
    app.keys("cmd-w right");
    app.keys("enter");
    app.settle();
    assert_eq!(app.titles(), ["query-1.sql"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), "one two!");
}

#[test]
fn save_as_names_the_tab() {
    let user = folder();
    let path = user.path().join("mine.sql");
    let mut app = start(folder());
    app.type_text("SELECT 1");
    app.keys("cmd-s");
    assert!(app.cx.did_prompt_for_new_path());
    let chosen = path.clone();
    app.cx.simulate_new_path_selection(|_| Some(chosen));
    app.settle();
    assert_eq!(app.titles(), ["mine.sql"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), "SELECT 1");
}

#[test]
fn dropped_files_open() {
    let user = folder();
    let path = user.path().join("a.sql");
    fs::write(&path, "dropped").unwrap();
    let mut app = start(folder());
    let position = point(px(600.), px(300.));
    let paths = ExternalPaths([path].into_iter().collect());
    app.cx.update(|window, cx| {
        for event in [
            FileDropEvent::Entered { position, paths },
            FileDropEvent::Pending { position },
            FileDropEvent::Submit { position },
        ] {
            window.dispatch_event(PlatformInput::FileDrop(event), cx);
        }
    });
    app.settle();
    assert_eq!(app.text(), "dropped");
}

#[test]
fn a_changed_file_is_shown_when_the_window_comes_back() {
    let user = folder();
    let path = user.path().join("a.sql");
    fs::write(&path, "one").unwrap();
    let mut app = start(folder());
    open(&mut app, path.clone());
    app.cx.deactivate_window();
    fs::write(&path, "two").unwrap();
    app.cx.update(|window, _| window.activate_window());
    app.settle();
    assert_eq!(app.text(), "two");
    let unsaved =
        app.view.read_with(app.cx, |view, cx| view.tabs().read(cx).active().unwrap().unsaved);
    assert!(!unsaved);
}

#[test]
fn everything_is_there_after_quitting() {
    let user = folder();
    let path = user.path().join("a.sql");
    fs::write(&path, "line\n".repeat(200)).unwrap();
    let mut app = start(folder());
    app.type_text("SELECT 1");
    open(&mut app, path.clone());
    app.keys("down down");
    app.type_text("new ");
    // Quits at once, long before anything is written by itself.
    let mut app = restart(app);
    assert_eq!(app.titles(), ["query-1.sql", "a.sql"]);
    assert!(app.text().starts_with("line\nline\nnew line\n"));
    app.type_text("er");
    assert!(app.text().starts_with("line\nline\nnew erline\n"), "the cursor is back");
    assert_eq!(fs::read_to_string(&path).unwrap(), "line\n".repeat(200));
    app.keys("ctrl-tab");
    assert_eq!(app.text(), "SELECT 1");
}
