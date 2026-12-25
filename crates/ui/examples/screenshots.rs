//! Draws the window without a screen and writes pictures of it:
//! `cargo run -p raptor-ui --example screenshots -- FOLDER`

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui_kit::{
    AppContext as _, Focusable as _, HeadlessAppContext, Keystroke, base::Root, px, size,
};
use raptor_app::{
    Folders, LocalService, ProfileId, ReadSettings, Restored, Setup,
    catalog::test_support::{shop_and_billing, snapshot},
};
use raptor_ui::{actions, workspace::Workspace};

const QUERY: &str = "-- Orders of this week, newest first
SELECT o.id, c.name, count(*) AS items, 'paid' AS state
FROM orders o
JOIN customers c ON c.id = o.customer_id
WHERE o.created > now() - INTERVAL 7 DAY AND o.missing = 1
GROUP BY o.id
LIMIT 50;

SELECT * FROM orders o JOIN order_items i ON i.order_id = o.id WHERE ";

fn main() {
    let folder = PathBuf::from(std::env::args_os().nth(1).expect("the folder for the pictures"));
    std::fs::create_dir_all(&folder).expect("a folder that can be written");
    for theme in ["light", "dark"] {
        let root = tempfile::tempdir().expect("a folder");
        let folders = Some(Folders::inside(root.path()).expect("folders"));
        let profile = ProfileId("shop".into());
        let catalogs = vec![(profile.clone(), snapshot(shop_and_billing()))];
        let setup = Setup { folders, catalogs, ..Setup::default() };
        let service = Arc::new(LocalService::new(setup));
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
            .expect("a window");
        let take = |name: &str, cx: &mut HeadlessAppContext| {
            cx.run_until_parked();
            cx.advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
            let picture = cx.capture_screenshot(window.into()).expect("a picture");
            picture.save(folder.join(format!("{name}-{theme}.png"))).expect("a file");
        };
        take("window", &mut cx);
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(actions::ShowPalette), cx);
        });
        take("palette", &mut cx);

        let view = opened.expect("the view");
        let editor = cx.update(|cx| view.read(cx).editor(cx).expect("an editor"));
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("escape").expect("a key"), cx);
            editor.update(cx, |editor, cx| {
                editor.set_source(Some(profile), Some("shop".into()), cx);
                editor.insert(QUERY, window, cx);
            });
            editor.read(cx).focus_handle(cx).focus(window, cx);
        });
        for letter in ["o", "."] {
            let _ = cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse(letter).expect("a key"), cx);
            });
            for _ in 0..50 {
                cx.run_until_parked();
                cx.advance_clock(Duration::from_millis(10));
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        take("editor", &mut cx);
    }
}
