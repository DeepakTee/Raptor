//! How long the main thread needs from a key press to the next frame, and how
//! long until the suggestions for it are drawn, in a file of 2,000 lines with
//! the large sample schema. Waiting for the display and the graphics chip are
//! not included:
//! `cargo run --release -p raptor-ui --example measure_typing`

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AppContext as _, Focusable as _, HeadlessAppContext, Keystroke, base::Root, px, size,
    test::TestWindowExt as _,
};
use raptor_app::{
    Folders, LocalService, ProfileId, Restored, Setup,
    catalog::test_support::{large, snapshot},
};
use raptor_ui::workspace::Workspace;

fn show(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |part: usize| times[(times.len() - 1) * part / 100].as_secs_f64() * 1000.;
    println!("{name}: median {:.2} ms, 95% {:.2} ms, worst {:.2} ms", at(50), at(95), at(100));
}

fn main() {
    let profile = ProfileId("large".into());
    let catalog = snapshot(large());
    let schema = catalog.schemas().next().expect("a schema");
    let (schema_name, table) =
        (schema.name().to_string(), schema.objects().next().expect("a table").name().to_string());
    let setup = Setup { catalogs: vec![(profile.clone(), catalog.clone())], ..Setup::default() };
    let root = tempfile::tempdir().expect("a folder");
    let folders = Some(Folders::inside(root.path()).expect("folders"));
    let service = Arc::new(LocalService::new(Setup { folders, ..setup }));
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
    let editor = loop {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(10));
        if let Some(editor) = cx.update(|cx| view.read(cx).editor(cx)) {
            break editor;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    let statement = format!(
        "SELECT a.id, count(*), 'text' -- note\nFROM {table} a\nWHERE a.id = 1\nLIMIT 10;\n"
    );
    let file = statement.repeat(500);
    let middle = statement.len() * 250;
    let _ = cx.update_window(window.into(), |_, window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_source(Some(profile.clone()), Some(schema_name.clone()), cx);
            editor.replace_all(file, window, cx);
            editor.select(middle..middle, cx);
        });
        editor.read(cx).focus_handle(cx).focus(window, cx);
        window.render_frame(cx);
    });
    let settle = |cx: &mut HeadlessAppContext| {
        for _ in 0..200 {
            cx.run_until_parked();
            cx.advance_clock(Duration::from_millis(10));
            std::thread::sleep(Duration::from_micros(500));
        }
    };
    settle(&mut cx);

    let (mut frames, mut lists) = (Vec::new(), Vec::new());
    let words = format!("select * from {table} b where b.id = 1 and b.");
    for _ in 0..12 {
        for letter in words.chars() {
            let key = Keystroke {
                key: if letter == ' ' { "space".into() } else { letter.to_string() },
                key_char: Some(letter.to_string()),
                ..Keystroke::default()
            };
            let start = Instant::now();
            let before = cx.update(|cx| editor.read(cx).version());
            let _ = cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(key, cx);
                window.render_frame(cx);
            });
            frames.push(start.elapsed());
            assert!(cx.update(|cx| editor.read(cx).version()) > before, "the key did nothing");
            // Until the answer for this key is on the window, if it has one.
            while start.elapsed() < Duration::from_millis(43) {
                cx.run_until_parked();
                cx.advance_clock(Duration::from_millis(8));
                cx.run_until_parked();
                if cx.update(|cx| editor.read(cx).is_answered()) {
                    if cx.update(|cx| editor.read(cx).suggestion().is_some()) {
                        let _ = cx.update_window(window.into(), |_, window, cx| {
                            window.render_frame(cx);
                        });
                        lists.push(start.elapsed());
                    }
                    break;
                }
                std::thread::sleep(Duration::from_micros(100));
            }
            // About as fast as a very fast typist.
            std::thread::sleep(Duration::from_millis(43).saturating_sub(start.elapsed()));
        }
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("escape").unwrap_or_default(), cx);
            window.dispatch_keystroke(Keystroke::parse("enter").unwrap_or_default(), cx);
        });
        settle(&mut cx);
    }
    println!("{} keys", frames.len());
    show("Key to frame, main thread", frames);
    show(&format!("Key to suggestions drawn ({} keys)", lists.len()), lists);
}
