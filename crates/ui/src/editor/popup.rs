//! The list of suggestions below the cursor.

use std::ops::Range;

use gpui_kit::{
    component::input::EditorState,
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{CompletionItem, CompletionList, ItemKind};

use super::SqlEditor;
use crate::{controls::floating, theme::ActiveLook as _};

gpui_kit::actions!(
    raptor_popup,
    [
        /// Takes the suggestion.
        TakeWithTab,
        /// Takes the suggestion, or ends the line.
        TakeWithEnter,
        /// Moves down.
        Next,
        /// Moves up.
        Previous,
        /// Moves down by a page.
        NextPage,
        /// Moves up by a page.
        PreviousPage,
        /// Closes the list.
        Dismiss
    ]
);

/// Only there while the list is open, so that it wins over the editor's keys.
pub(super) const CONTEXT: &str = "Suggestions";
const ROW: Pixels = px(24.);
const WIDTH: Pixels = px(420.);
const COMMENT: Pixels = px(240.);
/// As wide, but for a whole query.
const QUERY: Pixels = px(320.);
/// Lines of it that are shown.
const LINES: usize = 12;
/// Rows that are shown at once.
const SHOWN: usize = 10;

/// Binds its keys. Call it after `gpui_kit::init`, so that these win (UI-3).
pub fn init(cx: &mut App) {
    let open = Some("Suggestions > Input");
    cx.bind_keys([
        KeyBinding::new("tab", TakeWithTab, open),
        KeyBinding::new("enter", TakeWithEnter, open),
        KeyBinding::new("down", Next, open),
        KeyBinding::new("up", Previous, open),
        KeyBinding::new("pagedown", NextPage, open),
        KeyBinding::new("pageup", PreviousPage, open),
        KeyBinding::new("escape", Dismiss, open),
    ]);
}

/// An open list.
pub(super) struct Popup {
    pub items: Vec<CompletionItem>,
    pub replace: Range<usize>,
    pub selected: usize,
    /// The first row that is shown.
    first: usize,
    /// The user asked for it, so Enter always takes a suggestion.
    pub forced: bool,
}

impl Popup {
    /// A list, never empty. If it replaces one for the same place, the same
    /// suggestion stays selected.
    pub fn new(list: CompletionList, forced: bool, old: Option<Self>) -> Self {
        let same = old.as_ref().and_then(|old| {
            let item = &old.items[old.selected];
            let equal = |other: &CompletionItem| {
                (&other.label, other.kind, &other.insert) == (&item.label, item.kind, &item.insert)
            };
            list.items.iter().position(equal)
        });
        let mut popup = Self {
            replace: list.replace.start..list.replace.end,
            items: list.items,
            selected: same.unwrap_or(0),
            first: old.map_or(0, |old| old.first),
            forced,
        };
        popup.show();
        popup
    }

    pub fn step(&mut self, by: isize) {
        let last = self.items.len() - 1;
        self.selected = match by {
            // One step goes round, a page does not.
            -1 if self.selected == 0 => last,
            1 if self.selected == last => 0,
            by => self.selected.saturating_add_signed(by).min(last),
        };
        self.show();
    }

    fn show(&mut self) {
        self.first = self.first.clamp((self.selected + 1).saturating_sub(SHOWN), self.selected);
        self.first = self.first.min(self.items.len().saturating_sub(SHOWN));
    }

    fn scroll(&mut self, by: isize) {
        let last = self.items.len().saturating_sub(SHOWN);
        self.first = self.first.saturating_add_signed(by).min(last);
    }
}

fn icon(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Column => "icons/columns-3.svg",
        ItemKind::KeyColumn => "icons/key-round.svg",
        ItemKind::Table => "icons/table-2.svg",
        ItemKind::View => "icons/eye.svg",
        ItemKind::QueryTable => "icons/braces.svg",
        ItemKind::Schema => "icons/database.svg",
        ItemKind::Alias => "icons/at-sign.svg",
        ItemKind::Function => "icons/square-function.svg",
        ItemKind::Routine => "icons/workflow.svg",
        ItemKind::Keyword => "icons/a-large-small.svg",
        ItemKind::Snippet => "icons/list.svg",
        ItemKind::Favorite => "icons/star.svg",
        ItemKind::Value => "icons/quote.svg",
        ItemKind::JoinCondition => "icons/link.svg",
        ItemKind::AllColumns => "icons/asterisk.svg",
    }
}

/// Draws the list. Built after the editor is laid out, so that it stands at this
/// frame's cursor and not at the last one's.
pub(super) fn draw(
    popup: &Popup,
    editor: &Entity<EditorState>,
    cx: &Context<SqlEditor>,
) -> impl IntoElement + use<> {
    let rows: Vec<_> =
        popup.items.iter().cloned().enumerate().skip(popup.first).take(SHOWN).collect();
    let (selected, count) = (popup.selected, popup.items.len());
    let (editor, this) = (editor.downgrade(), cx.weak_entity());
    let list = canvas(
        move |_, window, cx| {
            let caret = editor.upgrade()?.read(cx).prepaint_caret_geometry()?;
            let left = caret.cursor_bounds().origin.x + caret.scroll_offset().x;
            let top = caret.cursor_bounds().origin.y + caret.scroll_offset().y;
            let chosen = rows.iter().find(|(row, _)| *row == selected).map(|(_, item)| item);
            let is_query = chosen.is_some_and(|item| item.kind == ItemKind::Favorite);
            let comment = chosen.and_then(|item| item.comment.clone());
            let side = if is_query { QUERY } else { COMMENT };
            let window_size = window.viewport_size();
            let width = if comment.is_some() { WIDTH + side } else { WIDTH };
            let mut height = ROW * rows.len() as f32 + px(2.);
            if let Some(text) = comment.as_ref().filter(|_| is_query) {
                // One suggestion alone would leave room for one line only.
                let lines = text.lines().count().min(LINES) as f32;
                height = height.max(caret.line_height() * lines + px(18.));
            }
            let below = top + caret.line_height() + px(4.);
            // Above the line if there is no room below, and never past the edge.
            let top = if below + height > window_size.height && top > height + px(4.) {
                top - height - px(4.)
            } else {
                below
            };
            let left = left.min(window_size.width - width - px(8.)).max(px(8.));
            let mut list =
                list(rows, selected, count, comment.map(|text| (text, is_query)), height, this, cx)
                    .into_any_element();
            list.prepaint_as_root(point(left, top), AvailableSpace::min_size(), window, cx);
            Some(list)
        },
        |_, list, window, cx| {
            if let Some(mut list) = list {
                list.paint(window, cx);
            }
        },
    );
    deferred(list)
}

fn list(
    rows: Vec<(usize, CompletionItem)>,
    selected: usize,
    count: usize,
    // And whether it is a whole query.
    comment: Option<(String, bool)>,
    height: Pixels,
    this: WeakEntity<SqlEditor>,
    cx: &App,
) -> impl IntoElement {
    let look = cx.look();
    let colors = look.theme.colors;
    let font = look.code_font.clone();
    let scrolled = this.clone();
    floating(cx)
        .id("suggestions")
        .flex_row()
        .text_size(look.size)
        .on_scroll(move |event, _, cx| {
            let lines = event.delta.pixel_delta(ROW).y / ROW;
            let by = if lines > 0. { -lines.ceil() } else { -lines.floor() } as isize;
            let _ = scrolled.update(cx, |this, cx| {
                if let Some(popup) = &mut this.popup {
                    popup.scroll(by);
                    cx.notify();
                }
            });
        })
        .child(div().id("rows").w(WIDTH).role(Role::ListBox).children(rows.into_iter().map(
            |(row, item)| {
                let (chosen, this) = (row == selected, this.clone());
                let key = item.kind == ItemKind::KeyColumn;
                div()
                    .id(row)
                    .role(Role::ListBoxOption)
                    .aria_label(item.label.clone())
                    .aria_selected(chosen)
                    .aria_position_in_set(row + 1)
                    .aria_size_of_set(count)
                    .h(ROW)
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(chosen, |row| row.bg(colors.selection))
                    .when(!chosen, |row| row.hover(move |style| style.bg(colors.hover)))
                    .child(
                        svg()
                            .path(icon(item.kind))
                            .flex_shrink_0()
                            .size(px(14.))
                            .text_color(if key { colors.accent } else { colors.muted }),
                    )
                    .child(
                        div()
                            .font_family(font.clone())
                            .whitespace_nowrap()
                            .min_w_0()
                            .truncate()
                            .child(item.label),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(180.))
                            .truncate()
                            .text_color(if chosen { colors.text } else { colors.muted })
                            .children(item.detail),
                    )
                    // On press, because the editor would lose the focus first.
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        let _ = this.update(cx, |this, cx| this.click(row, window, cx));
                    })
            },
        )))
        .when_some(comment, |list, (comment, is_query)| {
            list.child(
                div()
                    .w(if is_query { QUERY } else { COMMENT })
                    .h(height)
                    .p_2()
                    .border_l_1()
                    .border_color(colors.line)
                    .overflow_hidden()
                    .text_color(colors.muted)
                    .map(|side| {
                        if !is_query {
                            return side.child(comment);
                        }
                        let lines = comment.lines().take(LINES).map(|line| {
                            // An empty line would have no height.
                            let line = if line.is_empty() { " " } else { line };
                            div().truncate().child(line.replace('\t', "    "))
                        });
                        side.font_family(look.code_font.clone())
                            .text_size(look.code_size)
                            .children(lines)
                    }),
            )
        })
}

#[cfg(test)]
mod tests {
    use raptor_app::{CompletionItem, CompletionList, ItemKind};

    use super::{Popup, SHOWN};

    fn list(labels: &[usize]) -> CompletionList {
        let items = labels.iter().map(|n| CompletionItem {
            label: format!("t{n}"),
            insert: format!("t{n}"),
            cursor: None,
            kind: ItemKind::Table,
            detail: None,
            comment: None,
        });
        CompletionList { items: items.collect(), ..CompletionList::default() }
    }

    #[test]
    fn the_selection_is_always_visible() {
        let mut popup = Popup::new(list(&(0..30).collect::<Vec<_>>()), false, None);
        for (by, selected) in [(1, 1), (8, 9), (1, 10), (-1, 9), (-8, 1), (-1, 0), (-1, 29), (1, 0)]
        {
            popup.step(by);
            assert_eq!(popup.selected, selected);
            assert!((popup.first..popup.first + SHOWN).contains(&popup.selected));
        }
    }

    #[test]
    fn an_update_keeps_the_selection() {
        let mut popup = Popup::new(list(&[1, 2, 3]), false, None);
        popup.step(1);
        let popup = Popup::new(list(&[0, 1, 5, 2]), false, Some(popup));
        assert_eq!(popup.items[popup.selected].label, "t2");
        let popup = Popup::new(list(&[7]), false, Some(popup));
        assert_eq!(popup.selected, 0, "it is gone");
    }
}
