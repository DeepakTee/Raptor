//! How long the main thread needs for a frame while 100,000 rows are scrolled,
//! in a window full of cells. Waiting for the display and the graphics chip are
//! not included:
//! `cargo run --release -p raptor-ui --example measure_results`

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AppContext as _, HeadlessAppContext, Keystroke, ScrollDelta, base::Root, point, px, size,
    test::TestWindowExt as _,
};
use raptor_app::{
    Command, LocalService, Profile, ProfileId, Restored, Secret, SecretKind, ValueKind,
    samples::{SampleAnswer, SampleRows, SampleServer},
};
use raptor_ui::{
    actions::{FocusResults, Run},
    backend::Backend,
    status::Link,
    workspace::Workspace,
};

fn show(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |part: usize| times[(times.len() - 1) * part / 100].as_secs_f64() * 1000.;
    println!("{name}: median {:.2} ms, 95% {:.2} ms, worst {:.2} ms", at(50), at(95), at(100));
}

const QUERY: &str = "SELECT * FROM orders";
const ROWS: usize = 100_000;

fn rows() -> SampleAnswer {
    let columns: Vec<_> = (0..12).map(|ix| format!("column_{ix}")).collect();
    let kinds = [ValueKind::Integer, ValueKind::Text, ValueKind::Temporal, ValueKind::Decimal];
    let columns: Vec<_> =
        columns.iter().enumerate().map(|(ix, name)| (name.as_str(), kinds[ix % 4])).collect();
    let row = |row: usize| {
        let value = |column: usize| match column % 4 {
            0 => Some((row * 7919).to_string()),
            1 => (!row.is_multiple_of(5)).then(|| format!("Example of row {row}")),
            2 => Some(format!("2026-12-{:02} 10:{:02}:00", row % 28 + 1, row % 60)),
            _ => Some(format!("{}.{:02}", row % 1000, row % 100)),
        };
        (0..12).map(value).collect()
    };
    let rows = SampleRows::new(&columns, (0..ROWS).map(row).collect());
    SampleAnswer { results: vec![rows], ..SampleAnswer::default() }
}

fn main() {
    let root = tempfile::tempdir().expect("a folder");
    let server = SampleServer::default();
    server.with(|state| state.answers.insert(QUERY.into(), rows()));
    let service = Arc::new(LocalService::new(server.setup(root.path()).expect("folders")));
    let text = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(
        text,
        Arc::new(raptor_ui::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        raptor_ui::init(service, cx);
    });
    let mut opened = None;
    let window = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let view = cx.new(|cx| Workspace::new(Restored::default(), window, cx));
            opened = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })
        .expect("a window");
    let view = opened.expect("a view");
    let mut profile = Profile::new("large", "mysql", "127.0.0.1", 3306);
    profile.default_schema = Some("shop".into());
    let id = ProfileId(profile.id.clone());
    let secrets = vec![(SecretKind::DatabasePassword, Secret::from(""))];
    let command = Command::SaveProfile { profile: Box::new(profile), secrets };
    cx.update(|cx| Backend::send(cx, command, |_, _| {}));
    let mut chosen = false;
    loop {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(1));
        let (known, link) = cx.update(|cx| {
            let view = view.read(cx);
            (view.connections().read(cx).get(&id).is_some(), view.status().link.clone())
        });
        if known && !chosen && cx.update(|cx| view.read(cx).editor(cx).is_some()) {
            chosen = true;
            cx.update(|cx| view.update(cx, |view, cx| view.choose(id.clone(), cx)));
        }
        if link == Link::On {
            break;
        }
    }
    let _ = cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |view, cx| {
            view.results().update(cx, |results, cx| results.set_limit(None, cx));
            let editor = view.editor(cx).expect("an editor");
            editor.update(cx, |editor, cx| editor.replace_all(QUERY.into(), window, cx));
        });
        window.dispatch_action(Box::new(Run), cx);
    });
    let shown = |cx: &gpui_kit::App| {
        let grid = view.read(cx).results().read(cx).grid().cloned();
        grid.map_or(0, |grid| grid.read(cx).rows(cx))
    };
    while cx.update(|cx| shown(cx)) < ROWS {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    let _ = cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(FocusResults), cx);
        window.render_frame(cx);
    });
    let mut press = |key: &'static str| {
        let key = Keystroke::parse(key).expect("a key");
        let start = Instant::now();
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(key, cx);
            window.render_frame(cx);
        });
        let taken = start.elapsed();
        cx.run_until_parked();
        taken
    };
    press("cmd-down");
    show("move down", (0..500).map(|_| press("down")).collect());
    press("cmd-up");
    show("page down", (0..500).map(|_| press("pagedown")).collect());
    press("cmd-up");
    show("page down, all selected", {
        press("cmd-a");
        (0..500).map(|_| press("shift-pagedown")).collect()
    });
    let mut times = Vec::new();
    for _ in 0..1000 {
        let start = Instant::now();
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.scroll("table", ScrollDelta::Pixels(point(px(0.), px(-730.))), cx);
        });
        times.push(start.elapsed());
        cx.run_until_parked();
    }
    show("scroll with the wheel", times);
}
