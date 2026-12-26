//! The plan of a statement: a tree of steps, the details of one of them, and the
//! server's own text. It marks facts and gives no advice.

use std::{ops::Range, sync::Arc};

use gpui_kit::{
    base::{ElementExt as _, input::Copy},
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{Plan, PlanStep};

use super::{viewer::wrap, words::amount};
use crate::{
    actions::FocusEditor,
    theme::{ActiveLook as _, ROW},
};

const PADDING: Pixels = px(12.);
const CONTEXT: &str = "Plan";
/// How wide a number is.
const NUMBER: Pixels = px(72.);

gpui_kit::actions!(
    raptor_plan,
    [
        /// Moves to the step above.
        StepUp,
        /// Moves to the step below.
        StepDown,
        /// Goes back to the editor.
        LeavePlan
    ]
);

/// Binds its keys. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let inside = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", StepUp, inside),
        KeyBinding::new("down", StepDown, inside),
        KeyBinding::new("escape", LeavePlan, inside),
        KeyBinding::new("cmd-c", Copy, inside),
    ]);
}

/// A step, and how deep it is in the tree.
struct Row {
    depth: usize,
    /// Without the steps below, which are rows of their own.
    step: PlanStep,
    label: SharedString,
}

/// A plan.
pub struct PlanView {
    rows: Vec<Row>,
    notes: SharedString,
    measured: bool,
    selected: usize,
    /// What the server answered.
    text: String,
    /// The same, in lines that fit.
    lines: Arc<Vec<SharedString>>,
    letters: usize,
    shows_text: bool,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl Focusable for PlanView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PlanView {
    /// Shows a plan, or only the text if there is none.
    pub fn new(plan: Option<Plan>, text: String, cx: &mut Context<Self>) -> Self {
        let mut rows = Vec::new();
        let notes = plan.as_ref().map(|plan| plan.notes.join(", ")).unwrap_or_default();
        for step in plan.into_iter().flat_map(|plan| plan.steps) {
            add(step, 0, &mut rows);
        }
        let this = Self {
            measured: rows.iter().any(|row| row.step.measured.is_some()),
            selected: rows.iter().position(|row| row.step.most_expensive).unwrap_or(0),
            shows_text: rows.is_empty(),
            rows,
            notes: notes.into(),
            lines: Arc::new(wrap(&text, 80)),
            text,
            letters: 80,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
        };
        this.scroll.scroll_to_item(this.selected, ScrollStrategy::Center);
        this
    }

    /// Whether the plan could be read.
    pub fn has_tree(&self) -> bool {
        !self.rows.is_empty()
    }

    /// Whether the server's text is in front.
    pub fn shows_text(&self) -> bool {
        self.shows_text
    }

    /// Changes between the tree and the server's text.
    pub fn switch(&mut self, cx: &mut Context<Self>) {
        self.shows_text = !self.shows_text || !self.has_tree();
        self.scroll = UniformListScrollHandle::new();
        cx.notify();
    }

    /// What the server answered.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The steps as they are read aloud, each with its depth.
    pub fn labels(&self) -> Vec<(usize, String)> {
        self.rows.iter().map(|row| (row.depth, spoken(row))).collect()
    }

    /// What is known about the selected step, besides the numbers.
    pub fn details(&self) -> Vec<String> {
        let Some(Row { step, .. }) = self.rows.get(self.selected) else { return Vec::new() };
        let mut lines = Vec::new();
        if step.measured.and_then(|m| m.loops).is_some_and(|loops| loops > 1.0) {
            lines.push("Real rows and time are for each time it ran.".to_owned());
        }
        lines.extend(step.details.iter().cloned());
        lines
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix.min(self.rows.len().saturating_sub(1));
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.shows_text {
            let handle = self.scroll.0.borrow().base_handle.clone();
            let mut offset = handle.offset();
            let by = if down { -ROW } else { ROW };
            offset.y = (offset.y + by).clamp(-handle.max_offset().y, px(0.));
            handle.set_offset(offset);
            return cx.notify();
        }
        let next =
            if down { self.selected.saturating_add(1) } else { self.selected.saturating_sub(1) };
        self.select(next, cx);
    }

    fn fit(&mut self, width: Pixels, window: &Window, cx: &mut Context<Self>) {
        let look = cx.look();
        let system = window.text_system();
        let font = system.resolve_font(&font(look.code_font.clone()));
        let letter = system.ch_advance(font, look.code_size).unwrap_or(look.code_size * 0.6);
        let letters = (((width - PADDING * 2.) / letter).floor() as usize).max(8);
        if std::mem::replace(&mut self.letters, letters) != letters {
            self.lines = Arc::new(wrap(&self.text, letters));
            cx.notify();
        }
    }

    /// The numbers beside a step, by the names of their columns.
    fn columns(&self, step: Option<&PlanStep>) -> Vec<(&'static str, String)> {
        let show = |value: Option<f64>| value.map(amount).unwrap_or_default();
        let real = step.and_then(|step| step.measured).unwrap_or_default();
        let mut columns = vec![
            ("Rows", show(step.and_then(|step| step.rows))),
            ("Cost", show(step.and_then(|step| step.cost))),
        ];
        if self.measured {
            columns.extend([
                ("Real Rows", show(real.rows)),
                ("Time (ms)", show(real.time)),
                ("Loops", show(real.loops)),
            ]);
        }
        columns
    }

    fn draw_rows(
        &self,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = *cx.colors();
        let focused = self.focus.is_focused(window);
        let rows = range.filter_map(|ix| Some((ix, self.rows.get(ix)?)));
        rows.map(|(ix, row)| {
            let selected = ix == self.selected;
            let mark =
                |text: &'static str, color| div().flex_shrink_0().text_color(color).child(text);
            div()
                .id(ix)
                .test_support()
                .role(Role::TreeItem)
                .aria_label(spoken(row))
                .aria_level(row.depth + 1)
                .aria_selected(selected)
                .flex()
                .items_center()
                .gap_3()
                .w_full()
                .h(ROW)
                .pl(PADDING + px(16.) * row.depth as f32)
                .pr(PADDING)
                .when(selected, |this| {
                    this.bg(if focused { colors.selection } else { colors.hover })
                })
                .when(!selected, |this| this.hover(move |style| style.bg(colors.hover)))
                .child(div().min_w_0().truncate().child(row.label.clone()))
                .when(row.step.full_scan, |this| this.child(mark("Full scan", colors.warning)))
                .when(row.step.most_expensive, |this| {
                    this.child(mark("Most expensive", colors.error))
                })
                .child(div().flex_1())
                .children(self.columns(Some(&row.step)).into_iter().map(|(_, value)| {
                    div().flex_shrink_0().w(NUMBER).truncate().text_right().child(value)
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.select(ix, cx);
                }))
                .into_any_element()
        })
        .collect()
    }

    fn tree(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = cx.look().clone();
        let colors = look.theme.colors;
        let head = self
            .columns(None)
            .into_iter()
            .map(|(name, _)| div().flex_shrink_0().w(NUMBER).text_right().child(name));
        let details = self.details();
        let steps = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .h(ROW)
                    .px(PADDING)
                    .border_b_1()
                    .border_color(colors.line)
                    .text_color(colors.muted)
                    .child(div().flex_1().min_w_0().truncate().child("Step"))
                    .children(head),
            )
            .child(
                uniform_list(
                    "plan-steps",
                    self.rows.len(),
                    cx.processor(|this, range, window, cx| this.draw_rows(range, window, cx)),
                )
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0(),
            )
            .when(!self.notes.is_empty(), |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .px(PADDING)
                        .py_1()
                        .border_t_1()
                        .border_color(colors.line)
                        .text_color(colors.muted)
                        .truncate()
                        .child(self.notes.clone()),
                )
            });
        div().size_full().flex().child(steps).when(!details.is_empty(), |this| {
            this.child(
                div()
                    .id("plan-details")
                    .test_support()
                    .flex_shrink_0()
                    .w(relative(0.32))
                    .h_full()
                    .overflow_y_scroll()
                    .px(PADDING)
                    .py_2()
                    .border_l_1()
                    .border_color(colors.line)
                    .font_family(look.code_font.clone())
                    .text_size(look.code_size)
                    .children(details.into_iter().map(|line| div().child(line))),
            )
        })
    }
}

fn add(mut step: PlanStep, depth: usize, rows: &mut Vec<Row>) {
    let below = std::mem::take(&mut step.steps);
    let label = step.label().replace('\n', " ").into();
    rows.push(Row { depth, step, label });
    below.into_iter().for_each(|step| add(step, depth + 1, rows));
}

fn spoken(row: &Row) -> String {
    let mut text = row.label.to_string();
    for (says, words) in
        [(row.step.full_scan, "full scan"), (row.step.most_expensive, "most expensive")]
    {
        if says {
            text += &format!(", {words}");
        }
    }
    for (value, name) in [(row.step.rows, "rows"), (row.step.cost, "cost")] {
        if let Some(value) = value {
            text += &format!(", {name} {}", amount(value));
        }
    }
    text
}

impl Render for PlanView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = cx.look().clone();
        let height = (look.code_size * 1.5).round();
        let this = cx.weak_entity();
        let content = if self.shows_text {
            let lines = self.lines.clone();
            let draw = move |range: Range<usize>, _: &mut Window, _: &mut App| {
                let line = |ix: usize| {
                    div().h(height).whitespace_nowrap().children(lines.get(ix).cloned())
                };
                range.map(line).collect::<Vec<_>>()
            };
            uniform_list("plan-text", self.lines.len(), draw)
                .track_scroll(&self.scroll)
                .size_full()
                .px(PADDING)
                .font_family(look.code_font)
                .text_size(look.code_size)
                .line_height(height)
                .into_any_element()
        } else {
            self.tree(cx).into_any_element()
        };
        div()
            .id("plan")
            .test_support()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .role(if self.shows_text { Role::Group } else { Role::Tree })
            .aria_label("Plan of the statement")
            .size_full()
            .border_1()
            .border_color(if self.focus.is_focused(window) {
                look.theme.colors.accent
            } else {
                transparent_black()
            })
            .on_action(cx.listener(|this, _: &StepUp, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &StepDown, _, cx| this.step(true, cx)))
            .on_action(|_: &LeavePlan, window, cx| {
                window.dispatch_action(Box::new(FocusEditor), cx);
            })
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(this.text.clone()));
            }))
            .on_prepaint(move |bounds, window, cx| {
                let _ = this.update(cx, |this, cx| this.fit(bounds.size.width, window, cx));
            })
            .child(content)
    }
}
