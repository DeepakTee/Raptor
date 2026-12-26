//! Shows every state that the PRD lists, and a pinned result, without a real server.
//!
//! `cargo run -p raptor-ui --example states -- list` names them.
//! `cargo run -p raptor-ui --example states -- open query-error` opens one in a
//! window, to try. It keeps nothing.
//! `cargo run -p raptor-ui --example states -- draw FOLDER` writes a picture of
//! each in both themes.

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui_kit::{
    AnyWindowHandle, AppContext as _, AsyncApp, Entity, HeadlessAppContext, Keystroke, base::Root,
    px, size,
};
use raptor_app::{
    Command, DbError, ErrorKind, LocalService, Profile, ProfileId, ReadSettings, Restored,
    RunSummary, Secret, SecretKind, Stage, ValueKind,
    samples::{SampleAnswer, SampleRows, SampleServer},
};
use raptor_ui::{actions, backend::Backend, workspace::Workspace};

const STATES: [&str; 11] = [
    "first-launch",
    "connecting",
    "connection-failed",
    "schema-loading",
    "stale-schema",
    "query-running",
    "no-rows",
    "limited-result",
    "query-error",
    "connection-lost",
    "pinned-result",
];

const QUERY: &str = "SELECT id, status, total FROM orders ORDER BY id";
const TYPO: &str = "SELECT id, status, total FORM orders ORDER BY id";

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["draw", folder] => draw(folder.into()),
        ["open", name] if STATES.contains(&name) => open(name.to_owned()),
        _ => println!("list | open STATE | draw FOLDER\n\n{}", STATES.join("\n")),
    }
}

/// A server for a state, and the service that uses it.
fn service(name: &str, folder: &std::path::Path) -> (SampleServer, Arc<LocalService>) {
    let server = SampleServer::default();
    let columns =
        [("id", ValueKind::Integer), ("status", ValueKind::Text), ("total", ValueKind::Decimal)];
    let row = |ix: usize| {
        let total = format!("{}.{:02}", ix * 7919 % 1000, ix % 100);
        vec![
            Some((ix + 1).to_string()),
            Some(["new", "paid", "sent"][ix % 3].to_owned()),
            Some(total),
        ]
    };
    let count = if name == "no-rows" { 0 } else { 700 };
    let rows = SampleRows::new(&columns, (0..count).map(row).collect());
    let summary = RunSummary { elapsed: Duration::from_millis(12), ..RunSummary::default() };
    let mut answer = SampleAnswer { results: vec![rows], summary, ..SampleAnswer::default() };
    if name == "query-running" {
        // Nobody ever sends on this channel, and it stays open.
        let (keep, gate) = async_channel::bounded(1);
        std::mem::forget(keep);
        (answer.gate, answer.results) = (Some(gate), Vec::new());
    }
    if name == "connection-lost" {
        let mut error = DbError::new(Stage::Statement, "The server closed the connection.");
        error.kind = ErrorKind::ConnectionLost;
        (answer.error, answer.results) = (Some(error), Vec::new());
    }
    let text = "You have an error in your SQL syntax near 'orders ORDER BY id' at line 1";
    let mut error = DbError::new(Stage::Statement, text);
    (error.code, error.position) = (Some("1064".into()), TYPO.find("orders"));
    let wrong = SampleAnswer { error: Some(error), ..SampleAnswer::default() };
    server.with(|state| {
        state.answers.insert(QUERY.into(), answer);
        state.answers.insert(TYPO.into(), wrong);
        if name == "connection-failed" {
            let text = "The server refused the user name or the password.";
            state.failures = std::iter::repeat_with(|| DbError::new(Stage::DatabaseLogin, text))
                .take(9)
                .collect();
        }
    });
    let service = LocalService::new(server.setup(folder).expect("folders"));
    (server, Arc::new(service))
}

/// Brings the app into a state, as a user would.
async fn show(
    name: String,
    server: SampleServer,
    view: Entity<Workspace>,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) {
    async fn pause(cx: &mut AsyncApp) {
        cx.background_executor().timer(Duration::from_millis(400)).await;
    }
    pause(cx).await;
    if name == "first-launch" {
        return;
    }
    let mut profile = Profile::new("local-dev", "mysql", "127.0.0.1", 3306);
    profile.default_schema = Some("shop".into());
    profile.color = Some("blue".into());
    let id = ProfileId(profile.id.clone());
    let secrets = vec![(SecretKind::DatabasePassword, Secret::from(""))];
    let save = Command::SaveProfile { profile: Box::new(profile), secrets };
    cx.update(|cx| Backend::send(cx, save, |_, _| {}));
    pause(cx).await;

    // Reading the schemas never ends while this is there.
    let (keep, gate) = async_channel::bounded(1);
    std::mem::forget(keep);
    if name == "schema-loading" {
        server.with(|state| state.gate = Some(gate));
    } else if name == "connecting" {
        server.with(|state| state.login_gate = Some(gate));
    }
    cx.update(|cx| view.update(cx, |view, cx| view.choose(id, cx)));
    pause(cx).await;
    if name == "stale-schema" {
        let press = |action: Box<dyn gpui_kit::Action>, cx: &mut AsyncApp| {
            let _ = cx.update_window(window, |_, window, cx| window.dispatch_action(action, cx));
        };
        press(Box::new(actions::Disconnect), cx);
        pause(cx).await;
        let error = DbError::new(Stage::Statement, "The server is shutting down.");
        server.with(|state| state.unreadable = Some(error));
        press(Box::new(actions::Connect), cx);
        pause(cx).await;
        return;
    }
    let Some(editor) = view.read_with(cx, |view, cx| view.editor(cx)) else { return };
    let text = if name == "query-error" { TYPO } else { QUERY };
    let _ = cx.update_window(window, |_, window, cx| {
        editor.update(cx, |editor, cx| editor.replace_all(text.into(), window, cx));
    });
    pause(cx).await;
    if ["connecting", "connection-failed", "schema-loading"].contains(&name.as_str()) {
        return;
    }
    let key = Keystroke::parse("cmd-enter").expect("a key");
    let _ = cx.update_window(window, |_, window, cx| window.dispatch_keystroke(key, cx));
    // Long enough for a query that runs to show its seconds.
    for _ in 0..if name == "query-running" { 8 } else { 2 } {
        pause(cx).await;
    }
    if name == "pinned-result" {
        // Beside the same query again.
        for keys in ["cmd-alt-p", "cmd-enter", "cmd-alt-["] {
            let key = Keystroke::parse(keys).expect("a key");
            let _ = cx.update_window(window, |_, window, cx| window.dispatch_keystroke(key, cx));
            pause(cx).await;
        }
    }
}

fn open(name: String) {
    let folder = tempfile::tempdir().expect("a folder");
    let (server, service) = service(&name, folder.path());
    let app = gpui_kit::application().with_assets(raptor_ui::Assets);
    app.run(move |cx| {
        gpui_kit::init(cx);
        raptor_ui::init(service, cx);
        let opened = move |view: Entity<Workspace>, cx: &mut gpui_kit::App| {
            cx.activate(true);
            let window = cx.windows()[0];
            cx.spawn(async move |cx| show(name, server, view, window, cx).await).detach();
        };
        raptor_ui::open_window(opened, cx);
    });
}

fn draw(folder: PathBuf) {
    std::fs::create_dir_all(&folder).expect("a folder that can be written");
    for theme in ["light", "dark"] {
        for name in STATES {
            let root = tempfile::tempdir().expect("a folder");
            let (server, service) = service(name, root.path());
            let mut cx = HeadlessAppContext::with_platform(
                gpui_kit::platform::current_platform(true).text_system(),
                Arc::new(raptor_ui::Assets),
                gpui_kit::platform::current_headless_renderer,
            );
            cx.update(|cx| {
                gpui_kit::init(cx);
                raptor_ui::init(service, cx);
            });
            let mut read = ReadSettings::default();
            read.settings.theme = theme.into();
            let restored = Restored { settings: read, ..Restored::default() };
            let mut opened = None;
            let window = cx
                .open_window(size(px(1100.), px(700.)), |window, cx| {
                    let view = cx.new(|cx| Workspace::new(restored, window, cx));
                    opened = Some(view.clone());
                    cx.new(|cx| Root::new(view, window, cx))
                })
                .expect("a window")
                .into();
            let view = opened.expect("the view");
            let (tell, over) = async_channel::bounded(1);
            cx.update(|cx| {
                cx.spawn(async move |cx| {
                    show(name.into(), server, view, window, cx).await;
                    let _ = tell.send(()).await;
                })
                .detach();
            });
            while over.try_recv().is_err() {
                cx.run_until_parked();
                cx.advance_clock(Duration::from_millis(10));
                std::thread::sleep(Duration::from_millis(2));
            }
            let picture = cx.capture_screenshot(window).expect("a picture");
            picture.save(folder.join(format!("{name}-{theme}.png"))).expect("a file");
        }
    }
}
