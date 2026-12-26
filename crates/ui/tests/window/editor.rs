//! Suggestions, keys, colors and underlines, by typing into the real editor.

use std::time::Duration;

use gpui_kit::{ClipboardItem, Entity, Modifiers, MouseButton};
use raptor_app::{
    ProfileId, Setup,
    catalog::{CatalogDelta, SchemaChange, test_support},
};
use raptor_ui::{
    backend::Backend,
    editor::{Color, SqlEditor},
    workspace::Sheet,
};

use crate::support::{App, start_with};

fn profile() -> ProfileId {
    ProfileId("shop".into())
}

/// An editor that knows the schemas `shop` and `billing`.
fn shop() -> App {
    let catalog = test_support::snapshot(test_support::shop_and_billing());
    open(vec![(profile(), catalog)])
}

fn open(catalogs: Vec<(ProfileId, raptor_app::catalog::CatalogSnapshot)>) -> App {
    let root = tempfile::tempdir().unwrap();
    let mut app = start_with(root, Setup { catalogs, ..Setup::default() });
    let editor = editor(&mut app);
    editor.update(app.cx, |editor, cx| {
        editor.set_source(Some(profile()), Some("shop".into()), cx);
    });
    app.cx.update(|window, cx| {
        let focus = gpui_kit::Focusable::focus_handle(editor.read(cx), cx);
        focus.focus(window, cx);
    });
    app.draw();
    app
}

fn editor(app: &mut App) -> Entity<SqlEditor> {
    app.view.read_with(app.cx, |view, cx| view.editor(cx).unwrap())
}

impl App {
    /// Waits for the service, and draws.
    fn quiet(&mut self) {
        for _ in 0..2 {
            self.wait("answers", |view, cx| {
                let editor = view.editor(cx);
                !Backend::of(cx).read(cx).is_busy()
                    && editor.is_some_and(|editor| editor.read(cx).statements().is_some())
            });
            self.draw();
        }
    }

    fn write(&mut self, text: &str) {
        self.type_text(text);
        self.quiet();
    }

    fn list(&mut self) -> Vec<String> {
        let editor = editor(self);
        editor.read_with(self.cx, |editor, _| editor.suggestions())
    }

    fn selected(&mut self) -> Option<String> {
        let editor = editor(self);
        editor.read_with(self.cx, |editor, _| editor.suggestion())
    }

    /// The text, with `|` at the cursor.
    fn marked(&mut self) -> String {
        let editor = editor(self);
        editor.read_with(self.cx, |editor, cx| {
            let mut text = editor.text(cx);
            text.insert(editor.cursor(cx), '|');
            text
        })
    }

    fn cursor(&mut self, at: usize) {
        let editor = editor(self);
        editor.update(self.cx, |editor, cx| editor.select(at..at, cx));
        self.quiet();
    }

    fn underlined(&mut self) -> Vec<String> {
        let editor = editor(self);
        editor.read_with(self.cx, |editor, cx| {
            let text = editor.text(cx);
            editor.diagnostics().iter().map(|d| text[d.span.start..d.span.end].into()).collect()
        })
    }
}

#[test]
fn the_list_opens_by_itself_where_it_helps() {
    for (text, first) in [
        ("SELECT * FROM c", "customers"),
        ("SELECT * FROM ", "customers"),
        ("SELECT * FROM customers c JOIN ", "orders"),
        ("SELECT * FROM `", "customers"),
        ("SELECT * FROM billing.", "invoices"),
    ] {
        let mut app = shop();
        app.write(text);
        assert_eq!(app.selected().as_deref(), Some(first), "{text}");
    }
    let mut app = shop();
    app.write("SELECT 1 ");
    assert!(app.list().is_empty(), "a space alone opens nothing");
    app.write("\n");
    assert!(app.list().is_empty());
}

#[test]
fn nothing_opens_in_texts_and_comments() {
    for text in ["SELECT 'c", "SELECT 'c.", "-- c", "/* c", "SELECT \"cu"] {
        let mut app = shop();
        app.write(text);
        assert!(app.list().is_empty(), "{text}");
        app.keys("ctrl-space");
        app.quiet();
        assert!(app.list().is_empty(), "not even when asked: {text}");
    }
}

#[test]
fn tab_and_enter_take_the_suggestion() {
    for key in ["tab", "enter"] {
        let mut app = shop();
        app.write("SELECT * FROM cu");
        app.keys(key);
        assert_eq!(app.marked(), "SELECT * FROM customers|");
        assert!(app.list().is_empty());
        app.keys("cmd-z");
        assert_eq!(app.marked(), "SELECT * FROM cu|", "one step undoes it");
    }
}

#[test]
fn enter_ends_the_line_after_a_complete_word() {
    let mut app = shop();
    app.write("SELECT * FROM customers");
    assert_eq!(app.selected().as_deref(), Some("customers"));
    app.keys("enter");
    assert_eq!(app.marked(), "SELECT * FROM customers\n|");

    // But not if the user asked for the list, or needs what it inserts.
    let mut app = shop();
    app.write("SELECT * FROM customers");
    app.keys("escape ctrl-space");
    app.quiet();
    app.keys("enter");
    assert_eq!(app.marked(), "SELECT * FROM customers|");
    let mut app = shop();
    app.write("SELECT * FROM group");
    app.keys("enter");
    assert_eq!(app.marked(), "SELECT * FROM `group`|");
}

#[test]
fn both_shortcuts_open_the_list_and_escape_closes_it() {
    for keys in ["ctrl-space", "alt-escape"] {
        let mut app = shop();
        app.write("SELECT  FROM customers");
        app.keys("escape");
        app.cursor(7);
        assert!(app.list().is_empty());
        app.keys(keys);
        app.quiet();
        assert_eq!(app.list()[..3], ["id", "name", "email"]);
        app.keys("escape");
        assert!(app.list().is_empty());
        assert_eq!(app.marked(), "SELECT | FROM customers");
    }
}

#[test]
fn arrows_move_in_the_list_and_then_in_the_text() {
    let mut app = shop();
    app.write("SELECT c. FROM customers c\n");
    app.cursor(9);
    app.keys("ctrl-space");
    app.quiet();
    app.keys("down down up");
    assert_eq!(app.selected().as_deref(), Some("name"));
    app.keys("tab");
    assert_eq!(app.marked(), "SELECT c.name| FROM customers c\n");
    app.keys("down");
    assert_eq!(app.marked(), "SELECT c.name FROM customers c\n|");
}

#[test]
fn moving_the_cursor_closes_the_list() {
    let mut app = shop();
    app.write("SELECT * FROM cu");
    assert!(!app.list().is_empty());
    app.keys("left");
    assert!(app.list().is_empty());
}

#[test]
fn deleting_narrows_nothing_but_keeps_the_list() {
    let mut app = shop();
    app.write("SELECT * FROM ord");
    let narrow = app.list();
    app.keys("backspace backspace");
    app.quiet();
    assert!(app.list().len() >= narrow.len() && app.list().contains(&"orders".into()));
    app.keys("escape backspace");
    app.quiet();
    assert!(app.list().is_empty(), "deleting never opens it");
}

#[test]
fn tab_right_after_a_key_waits_for_the_right_list() {
    let mut app = shop();
    app.write("SELECT * FROM o");
    // The list for `o` is still open when Tab comes.
    app.cx.simulate_input("rder_");
    app.cx.simulate_input("i");
    app.keys("tab");
    app.quiet();
    assert_eq!(app.marked(), "SELECT * FROM order_items|");
}

#[test]
fn enter_right_after_a_key_still_ends_a_complete_line() {
    let mut app = shop();
    app.write("SELECT * FROM customer");
    app.cx.simulate_input("s");
    app.keys("enter");
    app.quiet();
    assert_eq!(app.marked(), "SELECT * FROM customers\n|");
}

#[test]
fn enter_is_never_lost() {
    // The next answer has no suggestions.
    let mut app = shop();
    app.write("SELECT * FROM customers");
    app.cx.simulate_input(";");
    app.keys("enter");
    app.quiet();
    assert_eq!(app.marked(), "SELECT * FROM customers;\n|");

    // The next letter comes before the answer.
    let mut app = shop();
    app.write("SELECT * FROM customers");
    app.cx.simulate_input(";");
    app.keys("enter");
    app.cx.simulate_input("x");
    app.quiet();
    assert_eq!(app.marked(), "SELECT * FROM customers;\nx|");
}

#[test]
fn pasted_text_opens_nothing() {
    let mut app = shop();
    app.cx.write_to_clipboard(ClipboardItem::new_string("SELECT * FROM cu".into()));
    app.keys("cmd-v");
    app.quiet();
    assert!(app.list().is_empty());
}

#[test]
fn gray_text_continues_a_join() {
    let mut app = shop();
    app.write("SELECT * FROM orders o JOIN customers c ON ");
    assert!(app.list().is_empty());
    app.keys("tab");
    assert_eq!(app.marked(), "SELECT * FROM orders o JOIN customers c ON o.customer_id = c.id|");
    app.write("\n");
    app.keys("tab");
    assert!(
        app.marked().ends_with("c.id\n    |") || app.marked().ends_with("c.id\n  |"),
        "then it indents"
    );
}

#[test]
fn a_function_puts_the_cursor_between_its_parentheses() {
    let mut app = shop();
    app.write("SELECT coun");
    app.keys("tab");
    assert_eq!(app.marked().to_uppercase(), "SELECT COUNT(|)");
}

#[test]
fn the_list_grows_while_the_schema_is_loading() {
    let mut app = open(vec![]);
    app.write("SELECT * FROM ");
    let learn = |app: &mut App, tables: &[&str]| {
        let tables = tables.iter().map(|t| test_support::table(t, &[("id", "bigint")])).collect();
        let delta = CatalogDelta {
            changes: vec![SchemaChange::Structure(raptor_app::catalog::SchemaDef {
                name: "shop".into(),
                objects: tables,
                ..Default::default()
            })],
            ..CatalogDelta::default()
        };
        app.cx.update(|_, cx| Backend::service(cx).learn(&profile(), delta));
        app.quiet();
    };
    app.keys("ctrl-space");
    learn(&mut app, &["beta", "delta"]);
    app.keys("ctrl-space");
    app.quiet();
    app.keys("down");
    assert_eq!(app.selected().as_deref(), Some("delta"));
    learn(&mut app, &["alpha", "beta", "delta"]);
    assert_eq!(app.list()[..3], ["alpha", "beta", "delta"]);
    assert_eq!(app.selected().as_deref(), Some("delta"), "the selection stays");
    app.keys("enter");
    assert_eq!(app.marked(), "SELECT * FROM delta|");
}

#[test]
fn unknown_names_are_underlined_but_not_while_typing() {
    let mut app = shop();
    app.write("SELECT nam, id FROM customers;\n");
    assert_eq!(app.underlined(), ["nam"]);
    // An edit elsewhere moves the line, also before the service has answered.
    app.cursor(0);
    app.cx.simulate_input(" ");
    assert_eq!(app.underlined(), ["nam"]);
    app.quiet();
    assert_eq!(app.underlined(), ["nam"]);
}

#[test]
fn words_have_colors() {
    let mut app = shop();
    app.write("SELECT count(id), 'a', 1 -- x");
    let editor = editor(&mut app);
    let found = editor.read_with(app.cx, |editor, cx| {
        let text = editor.text(cx);
        let parts = editor.colored().into_iter();
        parts.map(|(range, color)| (text[range].to_owned(), color)).collect::<Vec<_>>()
    });
    let expected = [
        ("SELECT", Color::Keyword),
        ("count", Color::Function),
        ("'a'", Color::Text),
        ("1", Color::Number),
        ("-- x", Color::Comment),
    ];
    assert_eq!(found, expected.map(|(text, color)| (text.to_owned(), color)));
}

#[test]
fn comments_toggle_and_find_opens() {
    let mut app = shop();
    app.write("SELECT 1");
    app.keys("cmd-/");
    assert_eq!(app.marked(), "-- SELECT 1|");
    app.keys("cmd-/");
    assert_eq!(app.marked(), "SELECT 1|");
    app.keys("cmd-/ cmd-z");
    assert_eq!(app.marked(), "SELECT 1|");
    app.keys("cmd-f");
    app.type_text("zz");
    assert_eq!(app.marked(), "SELECT 1|", "the keys go to the search field");
}

#[test]
fn an_accepted_suggestion_ranks_higher_next_time() {
    let mut app = shop();
    app.write("SELECT * FROM ");
    let before = app.list();
    let place = before.iter().position(|label| label == "products").unwrap();
    assert!(place > 0);
    for _ in 0..place {
        app.keys("down");
    }
    app.keys("tab");
    app.quiet();
    app.cx.executor().advance_clock(Duration::from_millis(50));
    app.write(";\nSELECT * FROM ");
    assert_eq!(app.selected().as_deref(), Some("products"));
}

impl App {
    /// The open details, a line for each.
    fn details(&mut self) -> Option<Vec<String>> {
        self.view.read_with(self.cx, |view, cx| match view.sheet() {
            Some(Sheet::Details(details)) => {
                let lines = details.read(cx).lines().iter();
                Some(lines.map(|(name, value)| format!("{name}: {value}")).collect())
            }
            _ => None,
        })
    }

    /// Clicks into the text with Cmd held down.
    fn command_click(&mut self, at: usize) {
        let editor = editor(self);
        let place = editor.read_with(self.cx, |editor, cx| editor.place_of(at..at + 1, cx));
        let place = place.expect("the text is drawn");
        // The left half, so that the cursor goes before the letter.
        let point = place.origin + gpui_kit::point(place.size.width * 0.2, place.size.height * 0.5);
        self.cx.simulate_click(point, Modifiers::command());
        self.quiet();
    }
}

#[test]
fn f12_goes_to_a_definition() {
    let mut app = shop();
    let text = "WITH x AS (SELECT o.total AS t FROM orders o)\nSELECT x.t, nothing FROM x ";
    app.write(text);
    for (at, marked) in [
        (text.rfind('x').unwrap(), "WITH |x AS"),
        (text.find("x.t").unwrap() + 3, "SELECT o.total AS |t"),
        (text.find("o.total").unwrap(), "orders |o"),
    ] {
        app.cursor(at);
        app.keys("f12");
        app.quiet();
        assert!(app.marked().contains(marked), "{at}: {}", app.marked());
        assert_eq!((app.details(), app.told()), (None, None));
    }

    app.cursor(text.find("total").unwrap() + 2);
    app.keys("f12");
    app.quiet();
    let lines = app.details().expect("the details of the table");
    assert!(lines.contains(&"Column: total, decimal(10,2)".into()), "{lines:?}");
    app.keys("escape");
    assert_eq!(app.details(), None);
    app.type_text("!");
    assert!(app.marked().contains("to!|tal"), "the editor has the focus again");

    let changed = app.text();
    app.cursor(changed.find("nothing").unwrap());
    app.keys("f12");
    app.quiet();
    assert_eq!(app.told().as_deref(), Some("It is not certain what this name stands for."));
    assert_eq!(app.details(), None);
}

#[test]
fn a_click_with_cmd_goes_to_a_definition() {
    let mut app = shop();
    let text = "SELECT o.id FROM orders o WHERE nothing = 1 ";
    app.write(text);
    app.command_click(7);
    assert_eq!(app.marked(), "SELECT o.id FROM orders |o WHERE nothing = 1 ");
    app.command_click(text.find("nothing").unwrap() + 2);
    assert_eq!(app.told().as_deref(), Some("It is not certain what this name stands for."));
    app.command_click(text.find("orders").unwrap() + 2);
    assert!(app.details().is_some());
    app.keys("escape");

    // Without Cmd it only moves the cursor.
    let editor = editor(&mut app);
    let place = editor.read_with(app.cx, |editor, cx| editor.place_of(7..8, cx)).unwrap();
    let point = place.origin + gpui_kit::point(place.size.width * 0.2, place.size.height * 0.5);
    app.cx.simulate_mouse_down(point, MouseButton::Left, Modifiers::none());
    app.cx.simulate_mouse_up(point, MouseButton::Left, Modifiers::none());
    app.quiet();
    assert_eq!(app.marked(), "SELECT |o.id FROM orders o WHERE nothing = 1 ");
}

#[test]
fn a_late_definition_is_dropped() {
    let mut app = shop();
    app.write("SELECT o.id FROM orders o ");
    let editor = editor(&mut app);
    editor.update(app.cx, |editor, cx| editor.select(7..7, cx));
    app.draw();
    // The cursor moves on before the answer can arrive.
    app.cx.update(|window, cx| {
        window.dispatch_action(Box::new(raptor_ui::actions::GoToDefinition), cx);
        editor.update(cx, |editor, cx| editor.select(3..3, cx));
    });
    app.quiet();
    assert_eq!(app.marked(), "SEL|ECT o.id FROM orders o ");
}
