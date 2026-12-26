//! The form for the values of a statement's placeholders.

use std::collections::HashMap;

use gpui_kit::{
    base::FocusTrapElement as _,
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{Literal, NeededValue, ValueProblem};

use crate::{
    actions::{Run, RunFile, Save},
    controls::{InputEvent, InputState, TextButton, field, floating},
    theme::ActiveLook as _,
};

gpui_kit::actions!(
    raptor_values,
    [
        /// Closes the form without running anything.
        Dismiss
    ]
);

const CONTEXT: &str = "ValuesForm";
/// More allowed values than this are not offered as buttons.
const MOST_CHOICES: usize = 24;

/// Binds its keys. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some("ValuesForm > Input")),
    ]);
}

/// What a value is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It gets quotes.
    Text,
    /// It gets none.
    Number,
    /// There is no value.
    Null,
}

/// What was entered for one name. A tab keeps it in memory for the next time.
#[derive(Clone, PartialEq, Eq)]
pub struct Entered {
    /// What it is.
    pub kind: Kind,
    /// What the field holds, also if the kind makes no use of it.
    pub text: String,
}

/// What the window has to do.
pub enum ValuesEvent {
    /// Close the form.
    Closed,
    /// Run with these values.
    Given {
        /// For the statement.
        values: Vec<(String, Literal)>,
        /// For the next time.
        entered: Vec<(String, Entered)>,
    },
}

struct Row {
    needed: NeededValue,
    input: Entity<InputState>,
    /// What it held last: the field also reports Enter as a change.
    text: SharedString,
    kind: Kind,
    problem: Option<ValueProblem>,
}

/// The form.
pub struct ValuesForm {
    rows: Vec<Row>,
    focus: FocusHandle,
}

impl EventEmitter<ValuesEvent> for ValuesForm {}

impl ValuesForm {
    /// The form for these values. `last` is what was entered in this tab before.
    pub fn new(
        needed: Vec<NeededValue>,
        last: &HashMap<String, Entered>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = needed.into_iter().enumerate().map(|(at, needed)| {
            let usual = if needed.hint.number { Kind::Number } else { Kind::Text };
            let last = last.get(&needed.name).cloned();
            let Entered { kind, text } =
                last.unwrap_or(Entered { kind: usual, text: String::new() });
            let input = cx.new(|cx| InputState::new(window, cx).default_value(text.clone()));
            cx.subscribe(&input, move |this, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    let row = &mut this.rows[at];
                    let text = input.read(cx).value();
                    if text == row.text {
                        return;
                    }
                    row.text = text;
                    row.problem = None;
                    // Who types something does not mean NULL.
                    if row.kind == Kind::Null {
                        row.kind = usual;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.submit(cx),
                _ => {}
            })
            .detach();
            Row { needed, input, text: text.into(), kind, problem: None }
        });
        let rows: Vec<_> = rows.collect();
        if let Some(first) = rows.first() {
            first.input.update(cx, |input, cx| input.focus(window, cx));
        }
        Self { rows, focus: cx.focus_handle() }
    }

    /// The names, and what is entered for them.
    pub fn entered(&self, cx: &App) -> Vec<(String, Entered)> {
        let entered = self.rows.iter().map(|row| {
            let text = row.input.read(cx).value().to_string();
            (row.needed.name.clone(), Entered { kind: row.kind, text })
        });
        entered.collect()
    }

    /// What is wrong with each value.
    pub fn problems(&self) -> Vec<Option<ValueProblem>> {
        self.rows.iter().map(|row| row.problem).collect()
    }

    /// Says what the value in a row is.
    pub fn set_kind(&mut self, row: usize, kind: Kind, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(row) {
            (row.kind, row.problem) = (kind, None);
            cx.notify();
        }
    }

    /// Enters one of the values that the column can have.
    pub fn choose(
        &mut self,
        row: usize,
        choice: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.rows.get(row) else { return };
        found.input.update(cx, |input, cx| input.set_value(choice, window, cx));
        self.set_kind(row, Kind::Text, cx);
    }

    /// Hands the values over if every one is valid.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let entered = self.entered(cx);
        for (row, (_, entered)) in self.rows.iter_mut().zip(&entered) {
            let wrong = entered.kind == Kind::Number && !Literal::is_number(&entered.text);
            row.problem = wrong.then_some(ValueProblem::NotANumber);
        }
        if self.rows.iter().any(|row| row.problem.is_some()) {
            return cx.notify();
        }
        let values = entered.iter().map(|(name, entered)| {
            let value = match entered.kind {
                Kind::Text => Literal::Text(entered.text.clone()),
                Kind::Number => Literal::Number(entered.text.clone()),
                Kind::Null => Literal::Null,
            };
            (name.clone(), value)
        });
        cx.emit(ValuesEvent::Given { values: values.collect(), entered });
    }

    fn row(&self, at: usize, row: &Row, cx: &mut Context<Self>) -> Div {
        let colors = *cx.colors();
        let this = cx.weak_entity();
        let kinds = [("Text", Kind::Text), ("Number", Kind::Number), ("NULL", Kind::Null)];
        let kinds = kinds.into_iter().map(|(label, kind)| {
            let this = this.clone();
            let id = SharedString::from(format!("kind-{at}-{label}"));
            TextButton::new(id, label).small().chosen(row.kind == kind).on_click(move |_, cx| {
                let _ = this.update(cx, |this, cx| this.set_kind(at, kind, cx));
            })
        });
        let hint = &row.needed.hint;
        let column = hint.column.as_ref().map(|column| match &hint.type_name {
            // The buttons show what is in an ENUM.
            Some(kind) if hint.choices.is_empty() => format!("{column}, {kind}"),
            _ => column.clone(),
        });
        let entered = row.input.read(cx).value();
        let choices = hint.choices.iter().take(MOST_CHOICES).enumerate().map(|(ix, choice)| {
            let (this, choice) = (this.clone(), choice.clone());
            let chosen = row.kind == Kind::Text && entered == choice;
            let id = SharedString::from(format!("choice-{at}-{ix}"));
            TextButton::new(id, choice.clone()).small().chosen(chosen).on_click(
                move |window, cx| {
                    let choice = choice.clone();
                    let _ = this.update(cx, |this, cx| this.choose(at, choice, window, cx));
                },
            )
        });
        let choices: Vec<_> = choices.collect();
        let input = field(&row.input, cx).aria_label(row.needed.name.clone());
        div()
            .flex()
            .gap_3()
            .child(
                div()
                    .w(px(120.))
                    .flex_shrink_0()
                    .pt_1()
                    .truncate()
                    .font_family(cx.look().code_font.clone())
                    .child(row.needed.name.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(input)
                    .child(div().flex().items_center().gap_1().children(kinds).children(
                        column.map(|column| {
                            div().min_w_0().truncate().text_color(colors.muted).child(column)
                        }),
                    ))
                    .when(!choices.is_empty(), |this| {
                        this.child(div().flex().flex_wrap().gap_1().children(choices))
                    })
                    .children(
                        row.problem
                            .map(|why| div().text_color(colors.error).child(why.to_string())),
                    ),
            )
    }
}

impl Render for ValuesForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> =
            self.rows.iter().enumerate().map(|(at, row)| self.row(at, row, cx)).collect();
        let weak = cx.weak_entity();
        let button = |id: &'static str, label, act: fn(&mut Self, &mut Context<Self>)| {
            let this = weak.clone();
            TextButton::new(id, label).on_click(move |_, cx| {
                let _ = this.update(cx, act);
            })
        };
        let height = (window.viewport_size().height - px(200.)).max(px(120.));
        floating(cx)
            .id("values-form")
            .key_context(CONTEXT)
            .role(Role::Dialog)
            .aria_label("Values for the statement")
            .w(px(600.))
            .p_4()
            .gap_3()
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(ValuesEvent::Closed)))
            // These would reach the tab behind the form.
            .on_action(cx.listener(|this, _: &Run, _, cx| this.submit(cx)))
            .on_action(cx.listener(|this, _: &RunFile, _, cx| this.submit(cx)))
            .on_action(cx.listener(|_, _: &Save, _, _| {}))
            .child(div().child("Values for the statement"))
            .child(
                div()
                    .id("values")
                    .flex()
                    .flex_col()
                    .gap_3()
                    .max_h(height)
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(button("cancel", "Cancel", |_, cx| cx.emit(ValuesEvent::Closed)))
                    .child(button("run", "Run", Self::submit).main()),
            )
            .focus_trap("values-form", &self.focus)
    }
}
