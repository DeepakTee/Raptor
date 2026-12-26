//! A list to choose from by typing: the palette, tables, connections, themes.

use std::{ops::Range, rc::Rc};

use gpui_kit::{
    prelude::{FluentBuilder as _, *},
    *,
};

use crate::{
    controls::{InputEvent, InputState, field, floating},
    theme::{ActiveLook as _, ROW},
};

gpui_kit::actions!(
    raptor_picker,
    [
        /// Moves down.
        Next,
        /// Moves up.
        Previous,
        /// Takes the selected line.
        Choose,
        /// Closes the list.
        Dismiss
    ]
);

const CONTEXT: &str = "Picker";
/// Rows that fit without scrolling.
const SHOWN: usize = 12;
/// Lines below the list.
const PREVIEW: usize = 8;
/// Letters of a long text that the search looks at.
const SEARCHED: usize = 10_000;

/// Binds its keys. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let inside = Some("Picker > Input");
    cx.bind_keys([
        KeyBinding::new("down", Next, inside),
        KeyBinding::new("up", Previous, inside),
        KeyBinding::new("ctrl-n", Next, inside),
        KeyBinding::new("ctrl-p", Previous, inside),
        KeyBinding::new("tab", Next, inside),
        KeyBinding::new("shift-tab", Previous, inside),
        KeyBinding::new("enter", Choose, inside),
        KeyBinding::new("escape", Dismiss, inside),
    ]);
}

/// What to do with a choice.
pub type Chosen = Rc<dyn Fn(&mut Window, &mut App)>;

/// One line of the list.
#[derive(Clone)]
pub struct Item {
    /// What the search looks at.
    pub label: SharedString,
    /// More about it, on the right.
    pub detail: SharedString,
    /// What choosing it does. Runs after the list is gone.
    pub chosen: Chosen,
    /// More to search in, in lower case.
    words: String,
    /// What the box below the list shows while the line is selected.
    preview: SharedString,
    /// One line below that.
    facts: SharedString,
}

impl Item {
    /// A line.
    pub fn new(
        label: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        chosen: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
            chosen: Rc::new(chosen),
            words: String::new(),
            preview: SharedString::default(),
            facts: SharedString::default(),
        }
    }

    /// Shows a line about it below its text.
    pub fn facts(mut self, facts: impl Into<SharedString>) -> Self {
        self.facts = facts.into();
        self
    }

    /// Also finds the line by this text, and shows its start below the list.
    pub fn text(mut self, text: &str) -> Self {
        let start = text.char_indices().nth(SEARCHED).map_or(text, |(at, _)| &text[..at]);
        self.words = format!("{} {start} {}", self.label, self.detail).to_lowercase();
        let lines = start.lines().take(PREVIEW).map(|line| line.replace('\t', "    "));
        self.preview = lines.collect::<Vec<_>>().join("\n").into();
        self
    }
}

/// The list has done its work.
pub struct Closed(pub Option<Chosen>);

/// The list and its search field.
pub struct Picker {
    items: Vec<Item>,
    /// Indexes into `items`, best first.
    found: Vec<usize>,
    selected: usize,
    nothing: SharedString,
    /// The lines stay in their order, and only whole words find them.
    in_order: bool,
    input: Entity<InputState>,
    scroll: UniformListScrollHandle,
    _typed: Subscription,
}

impl EventEmitter<Closed> for Picker {}

impl Picker {
    /// Opens a list and moves the focus into it. `hint` stands in the empty
    /// field, and `nothing` in the empty list.
    pub fn new(
        hint: &'static str,
        nothing: &'static str,
        items: Vec<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        input.update(cx, |input, cx| input.focus(window, cx));
        let _typed = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.search(cx);
            }
        });
        Self {
            found: (0..items.len()).collect(),
            items,
            selected: 0,
            nothing: nothing.into(),
            in_order: false,
            input,
            scroll: UniformListScrollHandle::new(),
            _typed,
        }
    }

    /// Keeps the lines in their order, for texts too long to rank.
    pub fn in_order(mut self) -> Self {
        self.in_order = true;
        self
    }

    /// The labels that are listed now, best first.
    pub fn labels(&self) -> Vec<SharedString> {
        self.found.iter().map(|&ix| self.items[ix].label.clone()).collect()
    }

    /// What is on the right of them.
    pub fn notes(&self) -> Vec<SharedString> {
        self.found.iter().map(|&ix| self.items[ix].detail.clone()).collect()
    }

    /// The line below the text of the selected one.
    pub fn selected_facts(&self) -> Option<SharedString> {
        self.found.get(self.selected).map(|&ix| self.items[ix].facts.clone())
    }

    /// The selected label.
    pub fn selected(&self) -> Option<SharedString> {
        self.found.get(self.selected).map(|&ix| self.items[ix].label.clone())
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value();
        if self.in_order {
            let typed = typed.to_lowercase();
            let fits = |item: &Item| typed.split_whitespace().all(|word| item.words.contains(word));
            let all = self.items.iter().enumerate();
            self.found = all.filter(|(_, item)| fits(item)).map(|(ix, _)| ix).collect();
            return self.searched(cx);
        }
        let mut found: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(ix, item)| Some((rank(&item.label, &typed)?, ix)))
            .collect();
        // Equal ones stay in their order.
        found.sort_unstable();
        self.found = found.into_iter().map(|(_, ix)| ix).collect();
        self.searched(cx);
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.found.len();
        if count > 0 {
            self.selected = (self.selected + if forward { 1 } else { count - 1 }) % count;
            self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        if let Some(&ix) = self.found.get(self.selected) {
            cx.emit(Closed(Some(self.items[ix].chosen.clone())));
        }
    }

    fn rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<impl IntoElement + use<>> {
        let colors = *cx.colors();
        range
            .map(|row| {
                let item = &self.items[self.found[row]];
                let selected = row == self.selected;
                div()
                    .id(row)
                    .test_support()
                    .role(Role::ListBoxOption)
                    .aria_label(item.label.clone())
                    .aria_selected(selected)
                    .w_full()
                    .h(ROW)
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .when(selected, |this| this.bg(colors.selection))
                    .when(!selected, |this| this.hover(move |style| style.bg(colors.hover)))
                    .child(div().truncate().child(item.label.clone()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(if selected { colors.text } else { colors.muted })
                            .child(item.detail.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = row;
                        this.choose(cx);
                    }))
            })
            .collect()
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *cx.colors();
        let count = self.found.len();
        let look = cx.look().clone();
        let selected = self.found.get(self.selected).map(|&ix| &self.items[ix]);
        let facts = selected.map(|item| item.facts.clone()).filter(|text| !text.is_empty());
        let preview = selected.map(|item| item.preview.clone()).filter(|text| !text.is_empty());
        floating(cx)
            .key_context(CONTEXT)
            .w(px(560.))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &Choose, _, cx| this.choose(cx)))
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(Closed(None))))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(Closed(None))))
            .child(
                div()
                    .p_1()
                    .border_b_1()
                    .border_color(colors.line)
                    .child(field(&self.input, cx).appearance(false)),
            )
            .child(if count == 0 {
                div().p_3().text_color(colors.muted).child(self.nothing.clone()).into_any_element()
            } else {
                uniform_list(
                    "picker",
                    count,
                    cx.processor(|this, range, _, cx| this.rows(range, cx)),
                )
                .track_scroll(&self.scroll)
                .h(ROW * count.min(SHOWN) as f32)
                .into_any_element()
            })
            .children(preview.map(|text| {
                // Always as high, so that the list does not move.
                div()
                    .id("preview")
                    .h(look.code_size * 1.4 * PREVIEW as f32 + px(16.))
                    .p_2()
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(colors.line)
                    .text_color(colors.muted)
                    .font_family(look.code_font)
                    .text_size(look.code_size)
                    .line_height(relative(1.4))
                    .children(text.lines().map(|line| {
                        // An empty line would have no height.
                        let line = if line.is_empty() { " " } else { line };
                        div().truncate().child(line.to_owned())
                    }))
            }))
            .children(facts.map(|text| {
                div()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(colors.line)
                    .child(div().truncate().child(text))
            }))
    }
}

/// How well a label fits what was typed. Less is better, and `None` is no fit.
/// Every word must be found: at the start, at the start of a word, anywhere, or
/// as single letters in order.
fn rank(label: &str, typed: &str) -> Option<(u8, usize)> {
    let label = label.to_lowercase();
    let mut worst = 0;
    for word in typed.to_lowercase().split_whitespace() {
        let kind = match label.find(word) {
            Some(0) => 0,
            Some(_) if starts_a_word(&label, word) => 1,
            Some(_) => 2,
            None => {
                let mut letters = label.chars();
                if !word.chars().all(|letter| letters.any(|other| other == letter)) {
                    return None;
                }
                3
            }
        };
        worst = worst.max(kind);
    }
    let length = if typed.trim().is_empty() { 0 } else { label.len() };
    Some((worst, length))
}

fn starts_a_word(label: &str, word: &str) -> bool {
    label.match_indices(word).any(|(at, _)| !label[..at].ends_with(char::is_alphanumeric))
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn the_best_fit_comes_first() {
        let sorted = |labels: &[&str], typed: &str| {
            let mut found: Vec<_> =
                labels.iter().filter_map(|l| Some((rank(l, typed)?, l.to_string()))).collect();
            found.sort();
            found.into_iter().map(|(_, label)| label).collect::<Vec<_>>()
        };
        assert_eq!(
            sorted(
                &["reorders", "big_orders", "orders_old", "orders", "oxrxdxexrxs", "x"],
                "orders"
            ),
            ["orders", "orders_old", "big_orders", "reorders", "oxrxdxexrxs"]
        );
        assert_eq!(sorted(&["Close Tab", "New Tab"], "tab ne"), ["New Tab"]);
        assert_eq!(rank("Übersicht", "üb"), Some((0, 10)));
        assert_eq!(rank("anything", ""), Some((0, 0)));
    }
}
