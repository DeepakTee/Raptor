//! What each state offers, and that no action needs a mouse.

use raptor_app::{DbError, Stage, samples::SampleServer};
use raptor_ui::{actions, status::Link};

use crate::{
    connections::{connected, save, start},
    results::showing,
    support::App,
};

/// A channel on which nobody ever sends.
fn closed_gate() -> async_channel::Receiver<()> {
    let (keep, gate) = async_channel::bounded(1);
    std::mem::forget(keep);
    gate
}

impl App {
    fn click(&mut self, id: &'static str) {
        self.draw();
        self.cx.update(|window, cx| {
            use gpui_kit::test::TestWindowExt as _;
            window.click(id, cx);
        });
        self.draw();
    }

    /// Whether shortcuts still reach the window.
    fn hears_shortcuts(&mut self) {
        let hidden = |app: &mut App| app.view.read_with(app.cx, |v, _| v.session().tree_hidden);
        let before = hidden(self);
        self.keys("cmd-b");
        assert_ne!(hidden(self), before);
        self.keys("cmd-b");
    }
}

#[test]
fn connecting_can_be_stopped_from_the_status_bar() {
    let server = SampleServer::default();
    server.with(|state| state.login_gate = Some(closed_gate()));
    let mut app = start(&server);
    let id = save(&mut app, "local-dev");
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    app.wait_for(&Link::Connecting);
    app.click("stop-connecting");
    app.wait_for(&Link::Off);
    // The button that had the focus is gone.
    app.hears_shortcuts();
}

#[test]
fn loading_can_be_stopped_by_name() {
    let server = SampleServer::default();
    server.with(|state| state.gate = Some(closed_gate()));
    let mut app = start(&server);
    let id = save(&mut app, "local-dev");
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    app.wait_for(&Link::Loading);
    app.keys("cmd-shift-p");
    app.type_text("stop connecting");
    app.keys("enter");
    app.wait_for(&Link::On);
}

#[test]
fn a_stale_schema_offers_a_refresh() {
    let server = SampleServer::default();
    let mut app = connected(&server);
    let error = DbError::new(Stage::Statement, "The server is shutting down.");
    server.with(|state| state.unreadable = Some(error));
    app.keys("cmd-r");
    app.wait("a stale schema", |view, _| view.status().stale);
    app.wait_for(&Link::On);
    server.with(|state| state.unreadable = None);
    app.click("refresh-stale");
    app.wait("a fresh schema", |view, _| !view.status().stale);
    app.hears_shortcuts();
}

#[test]
fn every_action_is_in_the_palette_somewhere() {
    let mut app = showing(5);
    let mut found = std::collections::HashSet::new();
    for place in ["cmd-2", "cmd-1", "cmd-3"] {
        app.keys(place);
        if place == "cmd-1" {
            app.keys("down");
        }
        app.keys("cmd-shift-p");
        found.extend(app.labels());
        app.keys("escape");
    }
    for entry in actions::ENTRIES {
        let name = entry.name.trim_end_matches('…');
        // The palette does not offer itself, and only a release has a page.
        let absent = name == "Command Palette"
            || entry.place == actions::Place::Help && actions::RELEASES.is_none();
        assert!(absent || found.contains(name), "{name}");
    }
}

#[test]
fn tab_reaches_the_buttons() {
    let mut app = showing(5);
    // Backwards from the grid are the buttons above it.
    app.keys("cmd-3 shift-tab enter");
    assert!(app.labels().iter().any(|label| label == "JSON"), "{:?}", app.labels());
    app.keys("escape");
    let mut steps = 0;
    while !app.is_picking() {
        steps += 1;
        assert!(steps < 5, "no way to the limit");
        app.keys("shift-tab enter");
    }
    assert!(app.labels().iter().any(|label| label.contains("1,000")), "{:?}", app.labels());
}
