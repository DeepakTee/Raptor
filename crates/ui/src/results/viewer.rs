//! One whole value, beside the grid. Only the lines in view are drawn, because
//! a value may have megabytes.

use std::{fmt::Write as _, ops::Range, sync::Arc};

use gpui_kit::{base::ElementExt as _, prelude::*, *};
use raptor_app::{CellValue, StoredResult, ValueKind, indent_json};

use super::marks::Place;
use crate::{
    controls::TextButton,
    theme::{ActiveLook as _, ROW},
};

const PADDING: Pixels = px(12.);
const CONTEXT: &str = "Value";
/// Bytes in a line of hex.
const BYTES: usize = 16;

gpui_kit::actions!(
    raptor_value,
    [
        /// Closes the value.
        CloseValue,
        /// Moves up by a line.
        LineUp,
        /// Moves down by a line.
        LineDown,
        /// Moves up by a page.
        PageUp,
        /// Moves down by a page.
        PageDown
    ]
);

/// Binds its keys. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let inside = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("escape", CloseValue, inside),
        KeyBinding::new("up", LineUp, inside),
        KeyBinding::new("down", LineDown, inside),
        KeyBinding::new("pageup", PageUp, inside),
        KeyBinding::new("pagedown", PageDown, inside),
        KeyBinding::new("cmd-c", base::input::Copy, inside),
    ]);
}

/// What the user does with the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueEvent {
    /// Put it on the clipboard.
    Copy,
    /// Close it.
    Close,
}

/// A value.
pub struct Value {
    result: Arc<StoredResult>,
    place: Place,
    lines: Arc<Vec<SharedString>>,
    /// The value may no longer be the one that the lines show.
    reading: Option<Task<()>>,
    /// Letters that fit into a line.
    letters: usize,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<ValueEvent> for Value {}

impl Focusable for Value {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Value {
    /// Shows the value of a cell.
    pub fn new(result: Arc<StoredResult>, place: Place, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            result,
            place,
            lines: Arc::default(),
            reading: None,
            letters: 40,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
        };
        this.read(cx);
        this
    }

    /// Shows another cell.
    pub fn show(&mut self, result: Arc<StoredResult>, place: Place, cx: &mut Context<Self>) {
        (self.result, self.place) = (result, place);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.read(cx);
    }

    /// The lines. Empty while they are read.
    pub fn lines(&self) -> &[SharedString] {
        if self.reading.is_some() { &[] } else { &self.lines }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let (result, place, letters) = (self.result.clone(), self.place, self.letters);
        let lines = cx.background_spawn(async move {
            let kind = result.columns().get(place.column).map(|c| c.kind).unwrap_or_default();
            let value = result.value(place.row as u64, place.column);
            value.map(|value| lines(value, kind, letters)).unwrap_or_default()
        });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let lines = lines.await;
            let _ = this.update(cx, |this, cx| {
                this.lines = Arc::new(lines);
                this.reading = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn scroll(&mut self, lines: f32, cx: &mut Context<Self>) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        let most = handle.max_offset().y;
        offset.y = (offset.y - line_height(cx) * lines).clamp(-most, px(0.));
        handle.set_offset(offset);
        cx.notify();
    }

    fn page(&self, cx: &App) -> f32 {
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        (height / line_height(cx) - 1.).max(1.)
    }

    fn fit(&mut self, width: Pixels, window: &Window, cx: &mut Context<Self>) {
        let look = cx.look();
        let text = window.text_system();
        let font = text.resolve_font(&font(look.code_font.clone()));
        let letter = text.ch_advance(font, look.code_size).unwrap_or(look.code_size * 0.6);
        let letters = (((width - PADDING * 2.) / letter).floor() as usize).max(8);
        if std::mem::replace(&mut self.letters, letters) != letters {
            self.read(cx);
        }
    }
}

fn line_height(cx: &App) -> Pixels {
    (cx.look().code_size * 1.5).round()
}

fn lines(value: CellValue, kind: ValueKind, letters: usize) -> Vec<SharedString> {
    match value {
        CellValue::Null => vec!["NULL".into()],
        CellValue::Text(text) if kind == ValueKind::Json => wrap(&indent_json(&text), letters),
        CellValue::Text(text) => wrap(&text, letters),
        CellValue::Binary(bytes) => bytes.chunks(BYTES).enumerate().map(hex_line).collect(),
    }
}

/// Breaks lines that are too long. The font gives every letter the same width.
pub(super) fn wrap(text: &str, letters: usize) -> Vec<SharedString> {
    let mut lines = Vec::new();
    for line in text.split('\n') {
        // Nothing would draw these at the right width.
        let line = line.strip_suffix('\r').unwrap_or(line).replace('\t', "    ");
        let (mut start, mut width) = (0, 0);
        for (at, letter) in line.char_indices() {
            let more = if u32::from(letter) < 0x1100 { 1 } else { 2 };
            if width + more > letters && width > 0 {
                lines.push(line[start..at].to_owned().into());
                (start, width) = (at, 0);
            }
            width += more;
        }
        lines.push(line[start..].to_owned().into());
    }
    lines
}

fn hex_line((ix, bytes): (usize, &[u8])) -> SharedString {
    let mut line = format!("{:06X} ", ix * BYTES);
    for at in 0..BYTES {
        let _ = match bytes.get(at) {
            Some(byte) => write!(line, " {byte:02X}"),
            None => write!(line, "   "),
        };
    }
    line.push_str("  ");
    line.extend(bytes.iter().map(|b| if (0x20..0x7f).contains(b) { char::from(*b) } else { '.' }));
    line.into()
}

impl Render for Value {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = cx.look().clone();
        let colors = look.theme.colors;
        let column = self.result.columns().get(self.place.column);
        let name = column.map(|column| column.name.clone()).unwrap_or_default();
        let kind = column.map(|column| column.type_name.clone()).unwrap_or_default();
        let (lines, height) = (self.lines.clone(), line_height(cx));
        let (this, other) = (cx.weak_entity(), cx.weak_entity());
        let measured = cx.weak_entity();
        div()
            .id("value")
            .test_support()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .role(Role::Group)
            .aria_label(format!("Value of {name}"))
            .size_full()
            .flex()
            .flex_col()
            .border_1()
            .border_color(if self.focus.is_focused(window) {
                colors.accent
            } else {
                transparent_black()
            })
            .on_action(cx.listener(|_, _: &CloseValue, _, cx| cx.emit(ValueEvent::Close)))
            .on_action(cx.listener(|this, _: &LineUp, _, cx| this.scroll(-1., cx)))
            .on_action(cx.listener(|this, _: &LineDown, _, cx| this.scroll(1., cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.scroll(-this.page(cx), cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.scroll(this.page(cx), cx)))
            .on_action(cx.listener(|_, _: &base::input::Copy, _, cx| cx.emit(ValueEvent::Copy)))
            .on_prepaint(move |bounds, window, cx| {
                let _ = measured.update(cx, |this, cx| this.fit(bounds.size.width, window, cx));
            })
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .h(ROW + px(8.))
                    .pl(PADDING)
                    .pr_1()
                    .child(div().truncate().child(name))
                    .child(div().flex_1().truncate().text_color(colors.muted).child(kind))
                    .child(TextButton::new("copy-value", "Copy").on_click(move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.emit(ValueEvent::Copy));
                    }))
                    .child(TextButton::new("close-value", "Close").on_click(move |_, cx| {
                        let _ = other.update(cx, |_, cx| cx.emit(ValueEvent::Close));
                    })),
            )
            .child(
                uniform_list("value-lines", lines.len(), move |range: Range<usize>, _, _| {
                    let line = |ix: usize| {
                        div().h(height).whitespace_nowrap().children(lines.get(ix).cloned())
                    };
                    range.map(line).collect::<Vec<_>>()
                })
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0()
                .px(PADDING)
                .font_family(look.code_font)
                .text_size(look.code_size)
                .line_height(height),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{CellValue, ValueKind, lines};

    fn shown(value: CellValue, kind: ValueKind, letters: usize) -> Vec<String> {
        lines(value, kind, letters).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn values_are_shown_whole() {
        let text = |text: &str| CellValue::Text(text.into());
        assert_eq!(shown(CellValue::Null, ValueKind::Text, 10), ["NULL"]);
        assert_eq!(shown(text(""), ValueKind::Text, 10), [""]);
        assert_eq!(shown(text("one\r\ntwo\n"), ValueKind::Text, 10), ["one", "two", ""]);
        assert_eq!(shown(text("abcdefg"), ValueKind::Text, 3), ["abc", "def", "g"]);
        assert_eq!(shown(text("日本語"), ValueKind::Text, 4), ["日本", "語"]);
        assert_eq!(
            shown(text("{\"id\":1.0}"), ValueKind::Json, 40),
            ["{", "  \"id\": 1.0", "}"],
            "indented, and the number as it was"
        );
        let bytes = CellValue::Binary((0..17).chain(*b"A").collect());
        let hex = shown(bytes, ValueKind::Binary, 4);
        assert!(hex[0].starts_with("000000  00 01") && hex[0].ends_with("................"));
        assert!(hex[1].starts_with("000010  10 41") && hex[1].ends_with(".A"));
    }
}
