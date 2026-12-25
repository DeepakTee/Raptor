//! How long the main thread needs for a frame of the schema tree with 5,000
//! tables: moving with the keyboard, and typing into the filter. Waiting for
//! the display and the graphics chip are not included:
//! `cargo run --release -p raptor-ui --example measure_tree`

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AppContext as _, HeadlessAppContext, Keystroke, base::Root, px, size, test::TestWindowExt as _,
};
use raptor_app::{
    Command, LocalService, Profile, ProfileId, Restored, Secret, SecretKind,
    catalog::test_support::{LARGE_TABLES, large},
    samples::SampleServer,
};
use raptor_ui::{backend::Backend, status::Link, workspace::Workspace};

fn show(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |part: usize| times[(times.len() - 1) * part / 100].as_secs_f64() * 1000.;
    println!("{name}: median {:.2} ms, 95% {:.2} ms, worst {:.2} ms", at(50), at(95), at(100));
}

fn main() {
    let root = tempfile::tempdir().expect("a folder");
    let server = SampleServer::default();
    server.with(|state| state.schemas = large());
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
    profile.default_schema = Some("app_0".into());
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
    press("cmd-1");
    press("home");
    let mut open = Vec::new();
    for _ in 0..100 {
        open.push(press("left"));
        open.push(press("right"));
    }
    show("open and close", open);
    show("move down", (0..500).map(|_| press("down")).collect());
    show("page down", (0..200).map(|_| press("pagedown")).collect());
    press("cmd-f");
    let typed = (0..60).flat_map(|_| ["o", "r", "d", "backspace", "backspace", "backspace"]);
    show("filter", typed.map(&mut press).collect());
    let rows = cx.update(|cx| view.read(cx).tree().read(cx).len());
    println!("{rows} rows, {LARGE_TABLES} tables in the catalog");
}
