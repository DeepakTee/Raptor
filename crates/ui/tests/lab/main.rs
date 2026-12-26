//! The window with real servers. Needs the lab: scripts/db-tests.sh

#![allow(dead_code)]

#[path = "../../../../testlab/lab.rs"]
mod lab;
#[path = "../window/support.rs"]
mod support;

use std::time::{Duration, Instant};

use gpui_kit::ClipboardItem;
use raptor_app::{Command, CopyFormat, EventKind, Profile, ProfileId, Secret, SecretKind, TabId};
use raptor_ui::{backend::Backend, status::Link};

use support::App;

const VERSIONS: [&str; 3] = ["MYSQL80", "MYSQL84", "MYSQL97"];

/// An app whose first tab is connected as root.
fn connected(server: &str) -> App {
    let mut app = support::start(tempfile::tempdir().unwrap());
    let mut profile = Profile::new("lab", "mysql", "localhost", lab::port(server));
    profile.user = lab::ROOT.0.into();
    profile.tls.ca_file = Some(lab::authority());
    profile.default_schema = Some("lab".into());
    let id = ProfileId(profile.id.clone());
    let secrets = vec![(SecretKind::DatabasePassword, Secret::from(lab::ROOT.1))];
    let command = Command::SaveProfile { profile: Box::new(profile), secrets };
    app.cx.update(|_, cx| Backend::send(cx, command, |_, _| {}));
    let saved = id.clone();
    app.wait("the profile", |view, cx| view.connections().read(cx).get(&saved).is_some());
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    app.wait("the connection", |view, _| view.status().link == Link::On);
    app
}

impl App {
    /// Runs this text in the tab in front, and waits for the end.
    fn run(&mut self, text: &str) {
        self.start_run(text);
        self.over();
    }

    fn start_run(&mut self, text: &str) {
        let editor = self.view.read_with(self.cx, |view, cx| view.editor(cx).unwrap());
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            editor.update(cx, |editor, cx| editor.replace_all(text, window, cx));
        });
        self.keys("cmd-shift-enter");
    }

    fn over(&mut self) {
        self.wait("the end of the run", |view, cx| {
            let tab = view.tabs().read(cx).active().unwrap();
            !tab.running && view.results().read(cx).job(tab.id).is_none()
        });
        self.draw();
    }

    fn row(&mut self, row: usize) -> Vec<String> {
        self.view.read_with(self.cx, |view, cx| {
            let grid = view.results().read(cx).grid().expect("a grid").read(cx);
            (0..).map_while(|column| grid.text(row, column, cx)).collect()
        })
    }

    fn sentence(&mut self) -> String {
        self.view.read_with(self.cx, |view, _| view.status().result.to_string())
    }

    fn messages(&mut self) -> String {
        self.view.read_with(self.cx, |view, cx| view.results().read(cx).messages())
    }

    fn in_transaction(&mut self) -> bool {
        self.view.read_with(self.cx, |view, _| view.status().transaction)
    }

    fn front(&mut self) -> TabId {
        self.view.read_with(self.cx, |view, cx| view.tabs().read(cx).active().unwrap().id)
    }
}

#[test]
fn exact_values_survive_display_copy_and_export() {
    let wide = "1234567890123456789012345678901234567.12345678901234567890";
    for server in VERSIONS {
        let mut app = connected(server);
        app.run(&format!(
            "SELECT 18446744073709551615 AS big, CAST('{wide}' AS DECIMAL(60, 20)) AS total, \
             '' AS note, NULL AS gone, x'00FF10' AS bytes, \
             CAST('2026-02-03 04:05:06.120000' AS DATETIME(6)) AS moment"
        ));
        let shown = app.row(0);
        let expected = [
            "18446744073709551615",
            wide,
            "",
            "NULL",
            "0x00FF10 (3 bytes)",
            "2026-02-03 04:05:06.120000",
        ];
        assert_eq!(shown, expected, "{server}");

        app.cx.write_to_clipboard(ClipboardItem::new_string("nothing".into()));
        app.keys("cmd-3 cmd-a cmd-c");
        let mut copied = String::new();
        support::wait(app.cx, "the clipboard", |cx| {
            copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
            copied != "nothing"
        });
        let line = |between: &str, bytes: &str| {
            ["18446744073709551615", wide, "\"\"", "", bytes, "2026-02-03 04:05:06.120000"]
                .join(between)
        };
        assert_eq!(copied.trim_end_matches('\n'), line("\t", "0x00FF10"));

        let path = app.path().join("result.csv");
        let result = app.view.read_with(app.cx, |view, cx| {
            view.results().read(cx).grid().unwrap().read(cx).handle()
        });
        let (path_now, format) = (path.clone(), CopyFormat::Csv);
        let command =
            Command::ExportResult { result, path: path_now, view: None, format, names: true };
        app.cx.update(|_, cx| {
            Backend::send(cx, command, |event, _| {
                assert!(!matches!(event, EventKind::Failed(_)), "{event:?}");
            });
        });
        app.wait("the file", |_, cx| !Backend::of(cx).read(cx).is_busy());
        let csv = std::fs::read_to_string(path).unwrap();
        assert_eq!(csv.lines().nth(1).unwrap(), line(",", "0x00FF10"), "{server}");

        // A search finds each of them as it is shown, but not the NULL.
        app.keys("cmd-3 cmd-f");
        for (text, found) in
            [("18446744073709551615", 1), ("0x00ff10", 1), ("04:05:06.12", 1), ("null", 0)]
        {
            app.keys("cmd-a");
            app.type_text(text);
            app.wait("the search", |_, cx| !Backend::of(cx).read(cx).is_busy());
            let tally = app.view.read_with(app.cx, |view, cx| {
                let grid = view.results().read(cx).grid().unwrap().read(cx);
                grid.view(cx).tally(&grid.search(cx).unwrap())
            });
            assert_eq!(tally.cells, found, "{server}: {text}");
        }
    }
}

#[test]
fn a_limit_of_500_knows_whether_there_is_more() {
    for server in VERSIONS {
        let mut app = connected(server);
        let rows = |count: usize| {
            // The limit inside does not count as the statement's own.
            format!(
                "SELECT * FROM (SELECT a.n AS a, b.n AS b FROM lab.numbers a \
                 JOIN lab.numbers b LIMIT {count}) x"
            )
        };
        app.run(&rows(500));
        assert!(app.sentence().starts_with("500 rows, "), "{}", app.sentence());
        assert!(!app.sentence().contains("limit"), "{server}: {}", app.sentence());
        app.run(&rows(501));
        assert!(app.sentence().starts_with("500 rows, limit reached"), "{}", app.sentence());
    }
}

#[test]
fn a_cancel_returns_within_a_second() {
    for server in VERSIONS {
        let mut app = connected(server);
        app.run("SET @before = 7");
        app.start_run("SELECT SLEEP(60)");
        std::thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        app.keys("cmd-.");
        app.over();
        assert!(start.elapsed() < Duration::from_secs(1), "{server}: {:?}", start.elapsed());
        assert!(app.messages().contains("Cancelled."), "{}", app.messages());
        app.run("SELECT @before");
        assert_eq!(app.row(0), ["7"], "the session still works, and is the same");
    }
}

#[test]
fn two_tabs_keep_their_own_transactions() {
    let mut app = connected("MYSQL84");
    app.run(
        "DROP DATABASE IF EXISTS lab_window; CREATE DATABASE lab_window; \
         CREATE TABLE lab_window.t (a INT); INSERT INTO lab_window.t VALUES (1)",
    );
    app.run("BEGIN; UPDATE lab_window.t SET a = 2 WHERE a = 1");
    assert!(app.in_transaction());
    let first = app.front();
    app.keys("cmd-t");
    app.wait("a tab", move |view, cx| {
        view.tabs().read(cx).active().is_some_and(|tab| tab.id != first)
            && view.editor(cx).is_some()
    });
    app.draw();
    app.run("SELECT a FROM lab_window.t");
    assert_eq!(app.row(0), ["1"], "the other tab has not committed");
    assert!(!app.in_transaction());
    app.keys("ctrl-tab");
    app.run("COMMIT");
    assert!(!app.in_transaction());
    app.keys("ctrl-tab");
    app.run("SELECT a FROM lab_window.t");
    assert_eq!(app.row(0), ["2"]);
    app.run("DROP DATABASE lab_window");
}

#[test]
fn a_typo_is_underlined_where_the_server_says() {
    let mut app = connected("MYSQL84");
    let text = "SELECT 1;\nSELECT 'é', 2 FORM lab.numbers";
    app.run(text);
    assert!(app.messages().contains("Error 1064"), "{}", app.messages());
    let failure =
        app.view.read_with(app.cx, |view, cx| view.editor(cx)?.read(cx).failure().cloned());
    let (span, _) = failure.expect("an underline");
    // The server points behind the alias that it takes the typo for.
    assert!(["FORM", "lab"].contains(&&text[span.range()]), "{}", &text[span.range()]);
}
