//! Draws the window without a screen and writes pictures of it:
//! `cargo run -p raptor-ui --example screenshots -- FOLDER [THEME…]`

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui_kit::{
    AppContext as _, Focusable as _, HeadlessAppContext, Keystroke, base::Root, px, size,
};
use raptor_app::{
    Command, DbError, LocalService, Profile, ProfileId, ReadSettings, Restored, RunSummary, Secret,
    SecretKind, Stage, ValueKind, Warning,
    catalog::{ObjectKind, ObjectName},
    samples::{SampleAnswer, SampleRows, SampleServer},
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

const VALUES: &str = "SELECT * FROM orders WHERE id > :first AND status = :status AND note = :note";

const RUN: &str = "SELECT * FROM orders ORDER BY created_at DESC;
UPDATE orders SET note = 'Two lines' WHERE id = 3;
SELECT * FROM ordrs";

const PLANNED: &str = "SELECT c.name, sum(o.total) FROM orders o \
JOIN customers c ON c.id = o.customer_id GROUP BY c.name ORDER BY 2 DESC";

/// As MySQL 8.4 answers it.
const PLAN: &str = r#"{"query_block": {"select_id": 1, "cost_info": {"query_cost": "9431.25"},
"ordering_operation": {"using_filesort": true, "grouping_operation": {"using_temporary_table": true,
"nested_loop": [{"table": {"table_name": "o", "access_type": "ALL", "possible_keys": ["by_customer"],
"rows_examined_per_scan": 48210, "rows_produced_per_join": 48210, "filtered": "100.00",
"cost_info": {"read_cost": "72.10", "eval_cost": "4821.00", "prefix_cost": "4893.10"},
"used_columns": ["id", "customer_id", "total"]}}, {"table": {"table_name": "c",
"access_type": "eq_ref", "possible_keys": ["PRIMARY"], "key": "PRIMARY", "key_length": "8",
"ref": ["shop.o.customer_id"], "rows_examined_per_scan": 1, "cost_info": {"read_cost": "2650.00",
"eval_cost": "1888.15", "prefix_cost": "9431.25"}}}]}}}}"#;

fn main() {
    let folder = PathBuf::from(std::env::args_os().nth(1).expect("the folder for the pictures"));
    std::fs::create_dir_all(&folder).expect("a folder that can be written");
    let mut themes: Vec<String> = std::env::args().skip(2).collect();
    if themes.is_empty() {
        themes = vec!["light".into(), "dark".into()];
    }
    for theme in &themes {
        let root = tempfile::tempdir().expect("a folder");
        std::fs::write(root.path().join("ssh_config"), "Host bastion bastion-eu\n")
            .expect("a file");
        let server = SampleServer::default();
        answers(&server);
        let mut setup = server.setup(root.path()).expect("folders");
        // The form then offers every kind of database.
        setup.engines.extend(raptor_app::Setup::default().engines.into_iter().skip(1));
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
        read.settings.theme = theme.clone();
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
            let object = ObjectName::new(kind, name);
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

        let _ = cx.update_window(window.into(), |_, window, cx| {
            editor.update(cx, |editor, cx| editor.replace_all(RUN.into(), window, cx));
        });
        press("cmd-up", &mut cx);
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("cmd-enter").expect("a key"), cx);
        });
        for _ in 0..10 {
            cx.run_until_parked();
            cx.advance_clock(Duration::from_millis(8));
            std::thread::sleep(Duration::from_millis(2));
        }
        // What runs is marked only for a moment.
        let picture = cx.capture_screenshot(window.into()).expect("a picture");
        picture.save(folder.join(format!("running-{theme}.png"))).expect("a file");
        take("results", &mut cx);
        press("cmd-3 down down down right right right shift-up space", &mut cx);
        take("value", &mut cx);
        press("escape cmd-f e x a m p l e space 1 2", &mut cx);
        take("search", &mut cx);
        act(Box::new(actions::FilterResults), &mut cx);
        take("filter", &mut cx);
        press("escape cmd-3 cmd-up cmd-right left", &mut cx);
        act(Box::new(actions::FilterByValue), &mut cx);
        take("filter-by-value", &mut cx);
        press("escape cmd-2 cmd-shift-enter", &mut cx);
        take("messages", &mut cx);
        press("cmd-y", &mut cx);
        take("history", &mut cx);
        press("escape cmd-alt-] cmd-3 cmd-shift-c", &mut cx);
        take("copy-as", &mut cx);
        press("escape cmd-2 cmd-up cmd-d", &mut cx);
        press("L a t e s t space o r d e r s", &mut cx);
        press("tab l a t e s t", &mut cx);
        take("favorite-form", &mut cx);
        press("enter cmd-down enter enter l a", &mut cx);
        take("favorite", &mut cx);
        press("escape cmd-shift-d", &mut cx);
        take("favorites", &mut cx);
        press("escape", &mut cx);
        let _ = cx.update_window(window.into(), |_, window, cx| {
            editor.update(cx, |editor, cx| editor.replace_all(VALUES.into(), window, cx));
            editor.read(cx).focus_handle(cx).focus(window, cx);
        });
        press("cmd-enter", &mut cx);
        press("x enter", &mut cx);
        take("values", &mut cx);
        press("escape", &mut cx);
        let _ = cx.update_window(window.into(), |_, window, cx| {
            editor.update(cx, |editor, cx| editor.replace_all(PLANNED.into(), window, cx));
            editor.read(cx).focus_handle(cx).focus(window, cx);
        });
        press("cmd-alt-enter cmd-3", &mut cx);
        take("plan", &mut cx);
        act(Box::new(actions::ShowPlanText), &mut cx);
        take("plan-text", &mut cx);
    }
}

/// What the statements in [`RUN`] answer.
fn answers(server: &SampleServer) {
    let columns = [
        ("id", ValueKind::Integer),
        ("customer", ValueKind::Text),
        ("total", ValueKind::Decimal),
        ("details", ValueKind::Json),
        ("note", ValueKind::Text),
        ("created_at", ValueKind::Temporal),
    ];
    let row = |ix: usize| {
        let note = [None, Some(String::new()), Some("Two\nlines".into())][ix % 3].clone();
        vec![
            Some((9_007_199_254_740_993 + ix as u64).to_string()),
            Some(format!("Example {ix}")),
            Some(format!("{}.{:02}", ix * 7919 % 1000, ix % 100)),
            Some(format!("{{\"items\":[{{\"sku\":\"A-{ix}\",\"count\":2}}],\"gift\":false}}")),
            note,
            Some(format!("2026-12-{:02} 10:{:02}:00", ix % 28 + 1, ix % 60)),
        ]
    };
    let rows = SampleRows::new(&columns, (0..700).map(row).collect());
    let summary = RunSummary { elapsed: Duration::from_millis(12), ..RunSummary::default() };
    let query = SampleAnswer { results: vec![rows], summary, ..SampleAnswer::default() };
    let warning = Warning { code: "1265".into(), message: "Data truncated for column".into() };
    let summary = RunSummary {
        affected_rows: 3,
        warnings: vec![warning],
        elapsed: Duration::from_millis(4),
        ..RunSummary::default()
    };
    let update = SampleAnswer { summary, ..SampleAnswer::default() };
    let mut error = DbError::new(Stage::Statement, "Table 'shop.ordrs' doesn't exist");
    (error.code, error.position) = (Some("1146".into()), Some(14));
    let wrong = SampleAnswer { error: Some(error), ..SampleAnswer::default() };
    server.with(|state| {
        for (text, answer) in RUN.split(";\n").zip([query, update, wrong]) {
            state.answers.insert(text.into(), answer);
        }
        let rows = SampleRows::new(&[("EXPLAIN", ValueKind::Text)], vec![vec![Some(PLAN.into())]]);
        let plan = SampleAnswer { results: vec![rows], ..SampleAnswer::default() };
        state.answers.insert(format!("EXPLAIN FORMAT=JSON {PLANNED}"), plan);
    });
}

/// Lets the service answer.
fn wait(cx: &mut HeadlessAppContext) {
    for _ in 0..50 {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(2));
    }
}
