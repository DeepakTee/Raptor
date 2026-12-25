//! Throwaway trial of the gpui-kit editor and table (M0-2).

pub mod engine;
mod grid;

use std::{cell::Cell, ops::Range, rc::Rc, time::Duration};

use engine::{Item, Token};
use gpui_kit::base::input::{
    Diagnostic, DiagnosticSeverity, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
};
use gpui_kit::component::input::{CompletionProvider, Editor, EditorState, Position, Rope};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lsp_types::{
    CompletionContext, CompletionItem, CompletionResponse, CompletionTriggerKind,
    InlineCompletionContext, InlineCompletionItem, InlineCompletionResponse,
};

pub use grid::Rows;

actions!(
    trial,
    [
        AcceptWithTab,
        AcceptWithEnter,
        SelectNext,
        SelectPrevious,
        Dismiss,
        Show
    ]
);

const OPEN: &str = "TrialPopup > Input";

pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    // Registered after the kit's own bindings, so these win while our popup is open.
    cx.bind_keys([
        KeyBinding::new("tab", AcceptWithTab, Some(OPEN)),
        KeyBinding::new("enter", AcceptWithEnter, Some(OPEN)),
        KeyBinding::new("down", SelectNext, Some(OPEN)),
        KeyBinding::new("up", SelectPrevious, Some(OPEN)),
        KeyBinding::new("escape", Dismiss, Some(OPEN)),
        KeyBinding::new("alt-escape", Show, Some("Input")),
        KeyBinding::new("ctrl-space", Show, Some("Input")),
    ]);
}

#[derive(Clone, Copy, PartialEq)]
pub enum PopupKind {
    Kit,
    Ours,
}

#[derive(Default)]
pub struct Popup {
    pub items: Vec<Item>,
    pub selected: usize,
    range: Range<usize>,
    forced: bool,
}

pub struct Trial {
    pub editor: Entity<EditorState>,
    pub grid: Entity<TableState<Rows>>,
    pub popup: Option<Popup>,
    grid_pane: Entity<GridPane>,
    popup_open: Rc<Cell<bool>>,
    _caret: Subscription,
}

impl Trial {
    pub fn new(text: String, kind: PopupKind, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let popup_open = Rc::new(Cell::new(false));
        let provider = Rc::new(Provider {
            trial: cx.weak_entity(),
            kind,
            popup_open: popup_open.clone(),
        });
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language("sql")
                .default_value(text);
            editor.lsp_mut().completion_provider = Some(provider);
            editor.set_highlighter_factory(
                Rc::new(|_| Some(Box::new(OurTokens::default()) as Box<dyn InputHighlighter>)),
                cx,
            );
            editor
        });
        let _caret = cx.observe(&editor, |this, editor, cx| {
            let caret = editor.read(cx).cursor();
            if this.popup.as_ref().is_some_and(|p| p.range.end != caret) {
                this.close(cx);
            }
        });
        let grid = cx.new(|cx| TableState::new(Rows::new(100_000), window, cx));
        Self {
            editor,
            grid_pane: cx.new(|_| GridPane(grid.clone())),
            grid,
            popup: None,
            popup_open,
            _caret,
        }
    }

    /// Opens the popup, or refreshes it in place: the selected item stays
    /// selected if it is still in the list.
    pub fn show(
        &mut self,
        range: Range<usize>,
        items: Vec<Item>,
        forced: bool,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return self.close(cx);
        }
        let same_word = self.popup.as_ref().filter(|p| p.range == range);
        let selected = same_word
            .and_then(|p| p.items.get(p.selected))
            .and_then(|old| items.iter().position(|i| i.label == old.label))
            .unwrap_or(0);
        let forced = forced || self.popup.as_ref().is_some_and(|p| p.forced);
        self.popup = Some(Popup {
            items,
            selected,
            range,
            forced,
        });
        self.popup_open.set(true);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.popup = None;
        self.popup_open.set(false);
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(popup) = &mut self.popup {
            popup.selected = popup
                .selected
                .saturating_add_signed(by)
                .min(popup.items.len() - 1);
            cx.notify();
        }
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.popup.take() else {
            return;
        };
        self.popup_open.set(false);
        let item = CompletionItem {
            label: popup.items[popup.selected].label.clone(),
            ..Default::default()
        };
        self.editor.update(cx, |editor, cx| {
            editor.insert_completion(&item, popup.range, window, cx);
        });
        cx.notify();
    }

    fn enter(&mut self, _: &AcceptWithEnter, window: &mut Window, cx: &mut Context<Self>) {
        // PRD: a newline when the popup opened by itself and the word is complete.
        let complete = self.popup.as_ref().is_some_and(|p| {
            let text = self
                .editor
                .read(cx)
                .text()
                .slice(p.range.clone())
                .to_string();
            !p.forced && text.eq_ignore_ascii_case(&p.items[p.selected].label)
        });
        if complete {
            self.close(cx);
            cx.propagate();
        } else {
            self.accept(window, cx);
        }
    }

    pub fn underline(&mut self, line: u32, columns: Range<u32>, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            if let Some(set) = editor.diagnostics_mut() {
                set.push(
                    Diagnostic::new(
                        Position::new(line, columns.start)..Position::new(line, columns.end),
                        "Unknown column",
                    )
                    .with_severity(DiagnosticSeverity::Error),
                );
            }
            cx.notify();
        });
    }

    fn render_popup(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let popup = self.popup.as_ref()?;
        let selected = popup.selected;
        let first = selected.saturating_sub(7);
        let rows: Vec<(usize, Item)> = popup
            .items
            .iter()
            .cloned()
            .enumerate()
            .skip(first)
            .take(8)
            .collect();
        let editor = self.editor.downgrade();
        let theme = gpui_kit::component::Theme::global(cx);
        let (bg, border, accent, muted) = (
            theme.popover,
            theme.border,
            theme.accent,
            theme.muted_foreground,
        );
        // Built in a deferred prepaint, after the editor's own, so the anchor is
        // this frame's caret and not the last one's.
        Some(deferred(canvas(
            move |_, window, cx| {
                let caret = editor.upgrade()?.read(cx).prepaint_caret_geometry()?;
                let origin = point(
                    caret.cursor_bounds().origin.x,
                    caret.cursor_bounds().origin.y
                        + caret.scroll_offset().y
                        + caret.line_height()
                        + px(4.),
                );
                let mut list = div()
                    .id("our-popup")
                    .occlude()
                    .w(px(280.))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .children(rows.into_iter().map(|(ix, item)| {
                        div()
                            .flex()
                            .justify_between()
                            .px_2()
                            .h(px(24.))
                            .when(ix == selected, |row| row.bg(accent))
                            .child(item.label)
                            .child(div().text_color(muted).child(item.detail))
                    }))
                    .into_any_element();
                list.prepaint_as_root(origin, AvailableSpace::min_size(), window, cx);
                Some(list)
            },
            |_, list, window, cx| {
                if let Some(mut list) = list {
                    list.paint(window, cx);
                }
            },
        )))
    }
}

impl Render for Trial {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(self.popup.is_some(), |root| root.key_context("TrialPopup"))
            .on_action(cx.listener(|this, _: &AcceptWithTab, window, cx| this.accept(window, cx)))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.close(cx)))
            .on_action(cx.listener(|this, _: &Show, window, cx| {
                // Deferred: the editor calls the provider at once, and the provider
                // updates this view, which is still borrowed here.
                let editor = this.editor.clone();
                window.defer(cx, move |window, cx| {
                    editor.update(cx, |editor, cx| editor.show_completions(window, cx));
                });
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(Editor::new(&self.editor).h_full()),
            )
            .child(div().flex_1().min_h_0().child(if cached_grid() {
                AnyView::from(self.grid_pane.clone())
                    .cached(StyleRefinement::default().size_full())
                    .into_any_element()
            } else {
                self.grid_pane.clone().into_any_element()
            }))
            .children(self.render_popup(cx))
    }
}

struct Provider {
    trial: WeakEntity<Trial>,
    kind: PopupKind,
    popup_open: Rc<Cell<bool>>,
}

impl CompletionProvider for Provider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let forced = trigger.trigger_kind == CompletionTriggerKind::INVOKED;
        let (range, items) = engine::suggest(&text.slice(..offset).to_string(), forced);
        let items = match self.kind {
            PopupKind::Kit => items
                .into_iter()
                .map(|i| CompletionItem {
                    label: i.label,
                    detail: Some(i.detail),
                    ..Default::default()
                })
                .collect(),
            PopupKind::Ours => {
                let _ = self
                    .trial
                    .update(cx, |trial, cx| trial.show(range, items, forced, cx));
                vec![] // the kit's own popup never opens
            }
        };
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    fn inline_completion(
        &self,
        text: &Rope,
        offset: usize,
        _: InlineCompletionContext,
        _: &mut Window,
        _: &mut App,
    ) -> Task<Result<InlineCompletionResponse>> {
        let found = (!self.popup_open.get())
            .then(|| engine::inline(&text.slice(..offset).to_string()))
            .flatten()
            .map(|text| InlineCompletionItem {
                insert_text: text.into(),
                filter_text: None,
                range: None,
                command: None,
                insert_text_format: None,
            });
        Task::ready(Ok(InlineCompletionResponse::Array(
            found.into_iter().collect(),
        )))
    }

    fn inline_completion_debounce(&self) -> Duration {
        Duration::ZERO
    }

    fn is_completion_trigger(&self, _: usize, _: &str, _: &mut App) -> bool {
        true
    }
}

/// Feeds tokens from our own lexer to the editor (CMP-6).
#[derive(Default)]
struct OurTokens {
    tokens: Vec<(Range<usize>, Token)>,
}

impl InputHighlighter for OurTokens {
    fn language(&self) -> SharedString {
        "sql".into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.tokens = engine::lex(&text.to_string());
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let first = self.tokens.partition_point(|(r, _)| r.end <= range.start);
        self.tokens[first..]
            .iter()
            .take_while(|(r, _)| r.start < range.end)
            .map(|(r, token)| {
                let color = match token {
                    Token::Keyword => Some(rgb(0x2f6fdb)),
                    Token::Text => Some(rgb(0x2e8b57)),
                    Token::Comment => Some(rgb(0x8a8f98)),
                    Token::Number => Some(rgb(0xb3541e)),
                    Token::Plain => None,
                };
                let style = HighlightStyle {
                    color: color.map(Into::into),
                    ..Default::default()
                };
                (r.start.max(range.start)..r.end.min(range.end), style)
            })
            .collect()
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        vec![]
    }
}

/// Set `TRIAL_CACHE_GRID` to reuse the grid's last frame while only the editor changes.
fn cached_grid() -> bool {
    std::env::var_os("TRIAL_CACHE_GRID").is_some()
}

struct GridPane(Entity<TableState<Rows>>);

impl Render for GridPane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(DataTable::new(&self.0))
    }
}
