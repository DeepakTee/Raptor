//! Draws the window without a screen and writes pictures of it:
//! `cargo run -p raptor-ui --example screenshots -- FOLDER`

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui_kit::{
    AppContext as _, Focusable as _, HeadlessAppContext, Keystroke, base::Root, px, size,
};
use raptor_app::{
    Command, LocalService, Profile, ProfileId, ReadSettings, Restored, Secret, SecretKind,
    catalog::{ObjectKind, ObjectName},
    samples::SampleServer,
};
use raptor_ui::{
    actions,
    backend::Backend,
    connections::Field,
    workspace::{Sheet, Workspace},
};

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
        std::fs::write(root.path().join("ssh_config"), "Host bastion bastion-eu\n")
            .expect("a file");
        let setup = SampleServer::default().setup(root.path()).expect("folders");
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
        let act = |action: Box<dyn gpui_kit::Action>, cx: &mut HeadlessAppContext| {
            let _ = cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_action(action, cx);
            });
            wait(cx);
        };
        let press = |keys: &'static str, cx: &mut HeadlessAppContext| {
            for key in keys.split(' ') {
                let key = Keystroke::parse(key).expect("a key");
                let _ = cx.update_window(window.into(), |_, window, cx| {
                    window.dispatch_keystroke(key, cx);
                });
                wait(cx);
            }
        };
        let view = opened.expect("the view");
        wait(&mut cx);
        take("first", &mut cx);
        act(Box::new(actions::ShowPalette), &mut cx);
        take("palette", &mut cx);
        press("escape", &mut cx);

        act(Box::new(actions::NewConnection), &mut cx);
        take("form", &mut cx);
        let form = cx.update(|cx| match view.read(cx).sheet() {
            Some(Sheet::Form(form)) => form.clone(),
            _ => panic!("no form"),
        });
        let _ = cx.update_window(window.into(), |_, window, cx| {
            form.update(cx, |form, cx| {
                form.set(Field::Host, "db.internal", window, cx);
                form.set(Field::Port, "x", window, cx);
                form.use_ssh(true, cx);
                form.show_advanced(true, cx);
                form.test(cx);
            });
        });
        take("form-all", &mut cx);
        press("escape", &mut cx);

        let mut profile = Profile::new("local-dev", "mysql", "127.0.0.1", 3306);
        profile.default_schema = Some("shop".into());
        profile.color = Some("green".into());
        let id = ProfileId(profile.id.clone());
        let secrets = vec![(SecretKind::DatabasePassword, Secret::from(""))];
        let save = Command::SaveProfile { profile: Box::new(profile), secrets };
        cx.update(|cx| Backend::send(cx, save, |_, _| {}));
        wait(&mut cx);
        cx.update(|cx| view.update(cx, |view, cx| view.choose(id, cx)));
        wait(&mut cx);
        let tree = cx.update(|cx| view.read(cx).tree().clone());
        let reveal = |kind, name: &str, cx: &mut HeadlessAppContext| {
            let object = ObjectName { kind, name: name.into() };
            let _ = cx.update_window(window.into(), |_, window, cx| {
                tree.update(cx, |tree, cx| tree.reveal("shop", object, window, cx));
            });
            wait(cx);
        };
        reveal(ObjectKind::Table, "orders", &mut cx);
        take("tree", &mut cx);
        reveal(ObjectKind::View, "paid_orders", &mut cx);
        press("space", &mut cx);
        take("details", &mut cx);
        press("escape", &mut cx);

        let editor = cx.update(|cx| view.read(cx).editor(cx).expect("an editor"));
        let _ = cx.update_window(window.into(), |_, window, cx| {
            editor.update(cx, |editor, cx| editor.insert(QUERY, window, cx));
            editor.read(cx).focus_handle(cx).focus(window, cx);
        });
        press("o .", &mut cx);
        take("editor", &mut cx);
    }
}

/// Lets the service answer.
fn wait(cx: &mut HeadlessAppContext) {
    for _ in 0..50 {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(2));
    }
}
