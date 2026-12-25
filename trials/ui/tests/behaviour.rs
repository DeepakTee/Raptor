//! Answers the M0-2 questions about behavior, through real key dispatch.

use gpui_kit::component::input::EditorState;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use lsp_types::CompletionItem;
use raptor_ui_trial::{PopupKind, Trial, engine::item};

fn open<'a>(
    text: &str,
    kind: PopupKind,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Trial>,
    Entity<EditorState>,
    &'a mut VisualTestContext,
) {
    cx.update(raptor_ui_trial::init);
    let text = text.to_string();
    let mut trial = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Trial::new(text.clone(), kind, window, cx));
        trial = Some(view.clone());
        gpui_kit::base::Root::new(view, window, cx)
    });
    let trial = trial.unwrap();
    let editor = trial.read_with(cx, |t, _| t.editor.clone());
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let end = editor.text().len();
            editor.focus(window, cx);
            editor.set_selected_range(end..end, cx);
        });
    });
    settle(cx);
    (trial, editor, cx)
}

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn keys(keys: &str, cx: &mut VisualTestContext) {
    for key in keys.split(' ') {
        cx.simulate_keystrokes(key);
        settle(cx);
    }
}

fn typed(text: &str, cx: &mut VisualTestContext) {
    for c in text.chars() {
        cx.simulate_input(&c.to_string());
        settle(cx);
    }
}

fn value(editor: &Entity<EditorState>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |e, _| e.value().to_string())
}

fn labels(trial: &Entity<Trial>, cx: &mut VisualTestContext) -> Vec<String> {
    trial.read_with(cx, |t, _| {
        t.popup
            .iter()
            .flat_map(|p| p.items.iter().map(|i| i.label.clone()))
            .collect()
    })
}

fn kit_items(names: &[&str]) -> Vec<CompletionItem> {
    names
        .iter()
        .map(|n| CompletionItem {
            label: (*n).into(),
            ..Default::default()
        })
        .collect()
}

// --- The kit's own popup -------------------------------------------------

#[gpui_kit::test]
fn kit_popup_keeps_our_ranking(cx: &mut TestAppContext) {
    let (_, editor, cx) = open("", PopupKind::Kit, cx);
    typed("c", cx);
    let order = editor.read_with(cx, |e, _| {
        e.completion_menu_state()
            .items
            .iter()
            .map(|i| i.label.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(order, ["customers", "customer_id", "created_at"]);
    keys("down down enter", cx);
    assert_eq!(value(&editor, cx), "created_at");
}

/// Documents a defect: this is why the product needs its own popup (UI-5).
#[gpui_kit::test]
fn kit_popup_loses_the_selection_when_updated(cx: &mut TestAppContext) {
    let (_, editor, cx) = open("", PopupKind::Kit, cx);
    typed("c", cx);
    keys("down", cx); // customer_id
    editor.update(cx, |e, cx| {
        e.present_completion_items(
            0,
            "c",
            kit_items(&["customers", "customer_id", "cities"]),
            cx,
        );
    });
    settle(cx);
    keys("enter", cx);
    assert_eq!(value(&editor, cx), "customers", "customer_id was selected");
}

/// Documents finding 11 of the TRD.
#[gpui_kit::test]
fn kit_popup_ignores_tab(cx: &mut TestAppContext) {
    let (_, editor, cx) = open("", PopupKind::Kit, cx);
    typed("cu", cx);
    keys("tab", cx);
    assert!(
        !value(&editor, cx).contains("customers"),
        "{:?}",
        value(&editor, cx)
    );
}

// --- Our popup over the kit's editor --------------------------------------

#[gpui_kit::test]
fn ours_opens_while_typing_in_our_order(cx: &mut TestAppContext) {
    let (trial, _, cx) = open("SELECT ", PopupKind::Ours, cx);
    typed("c", cx);
    assert_eq!(
        labels(&trial, cx),
        ["customers", "customer_id", "created_at"]
    );
    typed("r", cx);
    assert_eq!(labels(&trial, cx), ["created_at"]);
    keys("backspace", cx);
    assert_eq!(labels(&trial, cx).len(), 3);
}

#[gpui_kit::test]
fn ours_updates_in_place_without_moving_the_selection(cx: &mut TestAppContext) {
    let (trial, editor, cx) = open("SELECT ", PopupKind::Ours, cx);
    typed("c", cx);
    keys("down", cx); // customer_id
    trial.update(cx, |t, cx| {
        let items = ["cities", "customers", "country", "customer_id"]
            .map(|n| item(n, ""))
            .to_vec();
        t.show(7..8, items, false, cx);
    });
    settle(cx);
    assert_eq!(
        trial.read_with(cx, |t, _| t.popup.as_ref().unwrap().selected),
        3
    );
    keys("tab", cx);
    assert_eq!(value(&editor, cx), "SELECT customer_id");
}

#[gpui_kit::test]
fn tab_takes_popup_then_inline_then_indents(cx: &mut TestAppContext) {
    let (trial, editor, cx) = open("", PopupKind::Ours, cx);
    typed("cus", cx);
    keys("tab", cx);
    assert_eq!(value(&editor, cx), "customers");
    assert!(labels(&trial, cx).is_empty());

    typed(" ON ", cx);
    assert!(labels(&trial, cx).is_empty());
    keys("tab", cx);
    assert_eq!(value(&editor, cx), "customers ON o.customer_id = c.id");

    let before = value(&editor, cx);
    keys("tab", cx);
    let after = value(&editor, cx);
    assert!(
        after.len() > before.len() && after.trim_end() == before,
        "{after:?}"
    );
}

#[gpui_kit::test]
fn popup_wins_over_inline_text_when_both_apply(cx: &mut TestAppContext) {
    let (trial, editor, cx) = open("", PopupKind::Ours, cx);
    typed("x ON ", cx);
    keys("alt-escape", cx);
    assert!(!labels(&trial, cx).is_empty(), "Option+Esc opens the popup");
    keys("tab", cx);
    assert_eq!(value(&editor, cx), "x ON orders");
}

#[gpui_kit::test]
fn escape_closes_and_tab_then_indents(cx: &mut TestAppContext) {
    let (trial, editor, cx) = open("", PopupKind::Ours, cx);
    typed("cus", cx);
    keys("escape", cx);
    assert!(labels(&trial, cx).is_empty());
    keys("tab", cx);
    assert!(!value(&editor, cx).contains("customers"));
}

#[gpui_kit::test]
fn enter_accepts_or_breaks_the_line_when_the_word_is_complete(cx: &mut TestAppContext) {
    let (_, editor, cx) = open("", PopupKind::Ours, cx);
    typed("em", cx);
    keys("enter", cx);
    assert_eq!(value(&editor, cx), "email");
    keys("backspace", cx);
    typed("l", cx);
    keys("enter", cx);
    assert_eq!(value(&editor, cx), "email\n");
}

#[gpui_kit::test]
fn moving_the_caret_closes_the_popup(cx: &mut TestAppContext) {
    let (trial, _, cx) = open("", PopupKind::Ours, cx);
    typed("cus", cx);
    keys("left", cx);
    assert!(labels(&trial, cx).is_empty());
}

#[gpui_kit::test]
fn accepting_is_one_undo_step(cx: &mut TestAppContext) {
    let (_, editor, cx) = open("SELECT ", PopupKind::Ours, cx);
    typed("cus", cx);
    keys("tab cmd-z", cx);
    assert_eq!(value(&editor, cx), "SELECT cus");
}

#[gpui_kit::test]
fn diagnostics_are_accepted(cx: &mut TestAppContext) {
    let (trial, editor, cx) = open("SELECT nam FROM t", PopupKind::Ours, cx);
    trial.update(cx, |t, cx| t.underline(0, 7..10, cx));
    settle(cx);
    let found = editor.read_with(cx, |e, _| {
        e.diagnostics()
            .unwrap()
            .for_offset(8)
            .map(|d| d.message.to_string())
    });
    assert_eq!(found.as_deref(), Some("Unknown column"));
}
