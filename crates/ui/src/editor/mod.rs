//! The query editor. Only this module may use the kit's editor types (UI-1).

mod comment;
mod highlight;
mod popup;
mod provider;

use std::{ops::Range, rc::Rc, time::Duration};

use gpui_kit::{
    base::input::{self, InputEditsEvent, InputEvent},
    component::input::{Editor, EditorState, Rope, RopeExt as _},
    prelude::{FluentBuilder as _, *},
    *,
};
use lsp_types::CompletionItem as KitItem;
use raptor_app::{
    Command, CompletionList, CompletionTrigger, Diagnostic, EventKind, Inspection, ItemKind,
    ProfileId, Span, StatementSpan,
};

use self::{highlight::Colored, popup::Popup, provider::Shared};
use crate::{
    actions::{Find, GoToDefinition, ShowCompletion, ToggleComment},
    backend::Backend,
    theme::ActiveLook as _,
};

pub use highlight::Color;
pub use popup::init;

/// How long the statement that runs is marked.
const MARKED: Duration = Duration::from_millis(400);

/// What others may want to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// The user changed the text.
    Changed,
    /// The cursor or the selection moved.
    Moved,
}

/// A question to the completion engine.
struct Asked {
    text: Rope,
    cursor: usize,
    trigger: CompletionTrigger,
    /// The answer replaces a list for the same place, so the selection stays.
    again: bool,
    answered: bool,
}

/// An editor for one query file.
pub struct SqlEditor {
    state: Entity<EditorState>,
    shared: Rc<Shared>,
    window: AnyWindowHandle,
    profile: Option<ProfileId>,
    schema: Option<String>,
    /// Counts the changes.
    version: u64,
    /// The next change is not one of the user.
    loading: bool,
    popup: Option<Popup>,
    asked: Option<Asked>,
    /// Tab or Enter came before the answer that it is for.
    impatient: Option<Key>,
    inspecting: bool,
    /// The text or the schema changed while the last inspection was running.
    outdated: bool,
    statements: Vec<StatementSpan>,
    diagnostics: Vec<Diagnostic>,
    /// Where the server found an error in the last run, and which.
    failure: Option<(Span, String)>,
    marking: Option<Task<()>>,
    selection: Range<usize>,
    _watching: Vec<Subscription>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Tab,
    Enter,
}

impl Key {
    fn action(self) -> Box<dyn Action> {
        match self {
            Self::Tab => Box::new(input::IndentInline),
            Self::Enter => Box::new(input::Enter { secondary: false, shift: false }),
        }
    }
}

impl EventEmitter<EditorEvent> for SqlEditor {}

impl Focusable for SqlEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.focus_handle(cx)
    }
}

impl SqlEditor {
    /// An editor with a text.
    pub fn new(text: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shared = Rc::new(Shared::default());
        let provider = Rc::new(provider::Provider::new(cx.weak_entity(), shared.clone()));
        let (colored, mark) = (shared.colored.clone(), shared.mark.clone());
        let state = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language("sql")
                .folding(false)
                .auto_close(false)
                .soft_wrap(false)
                .default_value(text);
            state.lsp_mut().completion_provider = Some(provider);
            let factory = move |_: &str| -> Option<Box<dyn input::InputHighlighter>> {
                Some(Box::new(Colored::new(colored.clone(), mark.clone())))
            };
            state.set_highlighter_factory(Rc::new(factory), cx);
            state
        });
        let watching = vec![
            cx.observe_in(&state, window, |this, _, _, cx| this.moved(cx)),
            cx.subscribe(&state, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => this.changed(cx),
                InputEvent::Blur => this.close(cx),
                _ => {}
            }),
            cx.subscribe(&state, |this, _, event: &InputEditsEvent, cx| {
                for (edit, _) in event.edits() {
                    let (start, old, new) = (edit.start_byte, edit.old_end_byte, edit.new_end_byte);
                    this.diagnostics.retain_mut(|d| shift(&mut d.span, start, old, new));
                    this.failure.take_if(|(span, _)| !shift(span, start, old, new));
                }
                this.underline(cx);
            }),
            cx.subscribe_in(
                &Backend::of(cx),
                window,
                |this, _, event: &raptor_app::Event, _, cx| {
                    if let EventKind::CatalogChanged { profile, .. } = &event.kind
                        && this.profile.as_ref() == Some(profile)
                    {
                        this.refresh(cx);
                    }
                },
            ),
        ];
        let mut this = Self {
            state,
            shared,
            window: window.window_handle(),
            profile: None,
            schema: None,
            version: 0,
            loading: false,
            popup: None,
            asked: None,
            impatient: None,
            inspecting: false,
            outdated: false,
            statements: Vec::new(),
            diagnostics: Vec::new(),
            failure: None,
            marking: None,
            selection: 0..0,
            _watching: watching,
        };
        this.inspect(cx);
        this
    }

    // What others may read and do

    /// The whole text.
    pub fn text(&self, cx: &App) -> String {
        self.state.read(cx).text().to_string()
    }

    /// Counts the changes, so that a saved version can be told from this one.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The cursor, as a byte offset.
    pub fn cursor(&self, cx: &App) -> usize {
        self.state.read(cx).cursor()
    }

    /// What is selected, as byte offsets. Empty at the cursor if nothing is.
    pub fn selection(&self, cx: &App) -> Range<usize> {
        self.state.read(cx).selected_range()
    }

    /// Selects a part, or moves the cursor.
    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            let end = state.text().len();
            let fit = |at: usize| {
                let mut at = at.min(end);
                while !state.text().is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            let range = fit(range.start)..fit(range.end);
            state.set_selected_range(range, cx);
        });
    }

    /// Shows what another program has written. This is no change by the user,
    /// but one that they can undo.
    pub fn load(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.text(cx) != text {
            self.loading = true;
            self.replace_all(text, window, cx);
        }
    }

    /// Replaces the whole text. The user can undo it.
    pub fn replace_all(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| state.replace_all(text, window, cx));
    }

    /// Puts text at the cursor, in place of the selection.
    pub fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| state.replace(text.to_owned(), window, cx));
    }

    /// Where a part of the text is in the window, for tests.
    pub fn place_of(&self, range: Range<usize>, cx: &App) -> Option<Bounds<Pixels>> {
        self.state.read(cx).range_to_bounds(&range)
    }

    /// The first line that is shown.
    pub fn first_line(&self, cx: &App) -> usize {
        self.state.read(cx).visible_row_range().map_or(0, |rows| rows.start)
    }

    /// Shows this line at the top, once the editor is drawn.
    pub fn scroll_to(&mut self, line: usize, window: &mut Window) {
        let state = self.state.downgrade();
        // The height of a line is known only then.
        window.on_next_frame(move |_, cx| {
            let _ = state.update(cx, |state, cx| {
                if let Some(height) = state.line_height() {
                    state.set_scroll_offset(point(px(0.), -(height * line as f32)), cx);
                }
            });
        });
    }

    /// The user can look but not write.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| state.set_readonly(read_only, cx));
    }

    /// The connection and schema that names are looked up in.
    pub fn set_source(
        &mut self,
        profile: Option<ProfileId>,
        schema: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if (&self.profile, &self.schema) != (&profile, &schema) {
            (self.profile, self.schema) = (profile, schema);
            self.refresh(cx);
        }
    }

    /// What [`Self::set_source`] has set last.
    pub fn source(&self) -> (Option<ProfileId>, Option<String>) {
        (self.profile.clone(), self.schema.clone())
    }

    /// The statements in the text. Empty while the last change is not looked at.
    pub fn statements(&self) -> Option<&[StatementSpan]> {
        (!self.inspecting && !self.outdated).then_some(&self.statements)
    }

    /// What is underlined now.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Marks for a moment what runs now, and forgets the last error.
    pub fn mark(&mut self, span: Span, cx: &mut Context<Self>) {
        *self.shared.mark.borrow_mut() = Some(span.range());
        self.marking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MARKED).await;
            let _ = this.update(cx, |this, cx| {
                this.shared.mark.borrow_mut().take();
                this.state.update(cx, |_, cx| cx.notify());
            });
        }));
        self.failure = None;
        self.underline(cx);
    }

    /// What is marked as running now.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.shared.mark.borrow().clone()
    }

    /// Underlines the word where the server found an error, until the user
    /// changes it.
    pub fn fail(&mut self, at: usize, message: String, cx: &mut Context<Self>) {
        self.failure = word_at(&self.text(cx), at).map(|span| (span, message));
        self.underline(cx);
    }

    /// The word with the server's error, and what the server says.
    pub fn failure(&self) -> Option<&(Span, String)> {
        self.failure.as_ref()
    }

    /// The suggestions that are shown now.
    pub fn suggestions(&self) -> Vec<String> {
        self.popup.iter().flat_map(|p| p.items.iter().map(|item| item.label.clone())).collect()
    }

    /// The engine has answered the last question.
    pub fn is_answered(&self) -> bool {
        self.asked.as_ref().is_none_or(|asked| asked.answered)
    }

    /// The suggestion that Tab takes.
    pub fn suggestion(&self) -> Option<String> {
        self.popup.as_ref().map(|popup| popup.items[popup.selected].label.clone())
    }

    /// The kind of each token now, as it is colored.
    pub fn colored(&self) -> Vec<(Range<usize>, Color)> {
        self.shared.colored.borrow().clone()
    }

    // The text and its colors

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.version += 1;
        self.inspect(cx);
        if !std::mem::take(&mut self.loading) {
            cx.emit(EditorEvent::Changed);
        }
    }

    /// The schema is another one now.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.inspect(cx);
        let popup = self.popup.is_some();
        if let Some(asked) = self.asked.as_ref().filter(|_| popup) {
            let (text, cursor, trigger) = (asked.text.clone(), asked.cursor, asked.trigger);
            self.ask(text, cursor, trigger, true, cx);
        }
    }

    /// Has the text looked at: colors, statements and unknown names. Only one at
    /// a time, so a fast typist cannot fill the queue.
    fn inspect(&mut self, cx: &mut Context<Self>) {
        if self.inspecting {
            self.outdated = true;
            return;
        }
        (self.inspecting, self.outdated) = (true, false);
        let command = Command::Inspect {
            profile: self.profile.clone(),
            current_schema: self.schema.clone(),
            text: self.text(cx),
            document_version: self.version,
        };
        let this = cx.weak_entity();
        Backend::send(cx, command, move |event, cx| {
            let _ = this.update(cx, |this, cx| match event {
                EventKind::Inspected(found) => this.inspected(*found, cx),
                EventKind::Finished { .. } | EventKind::Failed(_) => {
                    this.inspecting = false;
                    if this.outdated {
                        this.inspect(cx);
                    }
                    cx.notify();
                }
                _ => {}
            });
        });
    }

    fn inspected(&mut self, found: Inspection, cx: &mut Context<Self>) {
        if found.document_version != self.version {
            return;
        }
        *self.shared.colored.borrow_mut() = highlight::colors(&found.tokens, &self.text(cx));
        self.statements = found.statements;
        self.diagnostics = found.diagnostics;
        self.underline(cx);
    }

    /// Draws the underlines again: every edit removes them.
    fn underline(&mut self, cx: &mut Context<Self>) {
        let caret = self.cursor(cx);
        let state = self.state.clone();
        state.update(cx, |state, cx| {
            let text = state.text().clone();
            // Not under a word that is still being written.
            let found = self.diagnostics.iter().filter(|d| {
                (caret < d.span.start || caret > d.span.end) && d.span.end <= text.len()
            });
            let found = found.map(|d| (d.span, &d.message));
            let failure = self.failure.iter().map(|(span, message)| (*span, message));
            let failure = failure.filter(|(span, _)| span.end <= text.len());
            let found = found.chain(failure).map(|(span, message)| {
                let place = text.offset_to_position(span.start)..text.offset_to_position(span.end);
                input::Diagnostic::new(place, message.clone())
                    .with_severity(input::DiagnosticSeverity::Error)
            });
            let found: Vec<_> = found.collect();
            if let Some(set) = state.diagnostics_mut() {
                set.reset(&text);
                set.extend(found);
            }
            cx.notify();
        });
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        let selection = self.selection(cx);
        if selection == self.selection {
            return;
        }
        self.selection = selection.clone();
        let here = self.asked.as_ref().is_some_and(|asked| asked.cursor == self.cursor(cx));
        if !here || !selection.is_empty() {
            self.close(cx);
        }
        if !self.diagnostics.is_empty() {
            self.underline(cx);
        }
        cx.emit(EditorEvent::Moved);
    }

    // Suggestions

    /// Asks the completion engine (CNC-2, CNC-3). The provider calls this while
    /// the editor is being changed, so it must not touch the editor.
    fn ask(
        &mut self,
        text: Rope,
        cursor: usize,
        trigger: CompletionTrigger,
        again: bool,
        cx: &mut Context<Self>,
    ) {
        let command = Command::Complete {
            profile: self.profile.clone(),
            current_schema: self.schema.clone(),
            text: text.to_string(),
            cursor,
            document_version: self.version,
            trigger,
        };
        // Typing on in a list that was asked for does not turn it into another.
        let trigger = match &self.asked {
            Some(asked) if self.popup.is_some() => match asked.trigger {
                CompletionTrigger::Invoked => CompletionTrigger::Invoked,
                CompletionTrigger::Typed => trigger,
            },
            _ => trigger,
        };
        self.shared.expect(cursor);
        if self.impatient.take() == Some(Key::Enter)
            && let Some(asked) = self.asked.as_ref().filter(|asked| asked.cursor < cursor)
        {
            self.end_line(asked.cursor, cx);
        }
        self.asked = Some(Asked { text, cursor, trigger, again, answered: false });
        let this = cx.weak_entity();
        let place = cursor;
        Backend::send(cx, command, move |event, cx| {
            let _ = this.update(cx, |this, cx| match event {
                EventKind::Completed(list) => this.answered(place, list, cx),
                EventKind::Failed(_) => this.failed(place, cx),
                _ => {}
            });
        });
    }

    /// Ends the line at a place that the user has typed past already.
    fn end_line(&self, place: usize, cx: &mut Context<Self>) {
        let (state, window) = (self.state.downgrade(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = state.update(cx, |state, cx| {
                    let cursor = state.cursor();
                    state.set_selected_range(place..place, cx);
                    state.replace("\n", window, cx);
                    state.set_selected_range(cursor + 1..cursor + 1, cx);
                });
            });
        });
    }

    fn failed(&mut self, place: usize, cx: &mut Context<Self>) {
        self.shared.answer(place, None);
        // A newer question makes the older one fail, which is no news.
        if let Some(asked) = self.asked.as_mut().filter(|asked| asked.cursor == place) {
            asked.answered = true;
            let key = self.impatient.take();
            self.close(cx);
            self.impatient = key;
            self.finish_key(cx);
        }
    }

    fn answered(&mut self, place: usize, list: CompletionList, cx: &mut Context<Self>) {
        let Some(asked) = &mut self.asked else { return };
        // The document, the cursor or the question may have changed (CNC-2).
        let state = self.state.read(cx);
        let current = asked.cursor == place
            && !asked.answered
            && state.cursor() == place
            && state.selected_range().is_empty()
            && *state.text() == asked.text;
        if !current {
            return;
        }
        asked.answered = true;
        let forced = asked.trigger == CompletionTrigger::Invoked;
        if list.items.is_empty() {
            let key = self.impatient.take();
            self.close(cx);
            self.shared.answer(place, list.inline);
            self.impatient = key;
            self.finish_key(cx);
            return;
        }
        self.shared.answer(place, None);
        let old = self.popup.take().filter(|_| asked.again);
        self.popup = Some(Popup::new(list, forced, old));
        self.shared.open.set(true);
        self.finish_key(cx);
        cx.notify();
    }

    /// Does what a key asked for that came before its answer.
    fn finish_key(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.impatient.take() else { return };
        let (this, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                // Without a suggestion the key does what it does without a list.
                if this.update(cx, |this, cx| !this.take(key, window, cx)).unwrap_or_default() {
                    window.dispatch_action(key.action(), cx);
                }
            });
        });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.impatient = None;
        if self.popup.take().is_some() {
            self.shared.open.set(false);
            cx.notify();
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(popup) = &mut self.popup {
            popup.step(by);
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    fn tab_or_enter(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        let waiting = self.asked.as_ref().is_some_and(|asked| !asked.answered);
        if self.popup.is_some() && waiting {
            // The list is still the one from before the last key.
            self.impatient = Some(key);
        } else if !self.take(key, window, cx) {
            cx.propagate();
        }
    }

    /// Takes the selected suggestion. False if the key means something else.
    fn take(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(popup) = &self.popup else { return false };
        let item = &popup.items[popup.selected];
        let typed = self.state.read(cx).text().slice(popup.replace.clone()).to_string();
        if key == Key::Enter && !popup.forced && typed.eq_ignore_ascii_case(&item.insert) {
            // The word is complete already, so Enter ends the line.
            self.close(cx);
            return false;
        }
        self.accept(window, cx);
        true
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut popup) = self.popup.take() else { return };
        self.shared.open.set(false);
        self.asked = None;
        let item = popup.items.swap_remove(popup.selected);
        let start = popup.replace.start;
        self.state.update(cx, |state, cx| {
            let inserted = KitItem { label: item.insert.clone(), ..KitItem::default() };
            state.insert_completion(&inserted, popup.replace, window, cx);
            if let Some(cursor) = item.cursor {
                state.set_selected_range(start + cursor..start + cursor, cx);
            }
        });
        // Only names from the schema are remembered.
        if item.kind != ItemKind::Favorite
            && let Some(profile) = self.profile.clone()
        {
            Backend::send(cx, Command::Accept { profile, label: item.label }, |_, _| {});
        }
        cx.notify();
    }

    fn click(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(popup) = &mut self.popup {
            popup.selected = row;
            self.accept(window, cx);
        }
    }

    fn show(&mut self, _: &ShowCompletion, _: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        if state.is_composing() || !state.is_editable() {
            return;
        }
        let (text, cursor) = (state.text().clone(), state.cursor());
        self.ask(text, cursor, CompletionTrigger::Invoked, false, cx);
    }

    /// Cmd+click goes to a definition (DEF-3). Not before the button is up again, or
    /// moving the mouse would select from the new place.
    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let (at, _) = state.index_for_mouse_position(event.position);
        if event.button == MouseButton::Left
            && event.click_count == 1
            && event.modifiers == Modifiers::command()
            && self.popup.is_none()
            // Pressing the button has put the cursor there.
            && state.selected_range() == (at..at)
        {
            window.dispatch_action(Box::new(GoToDefinition), cx);
        }
    }

    // Editing

    fn toggle_comment(&mut self, _: &ToggleComment, window: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
        self.state.update(cx, |state, cx| {
            if !state.is_editable() {
                return;
            }
            let change = comment::toggle(&state.text().to_string(), state.selected_range());
            state.set_selected_range(change.range, cx);
            state.replace(change.text, window, cx);
            state.set_selected_range(change.selection, cx);
        });
    }

    fn find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
        self.focus_handle(cx).focus(window, cx);
        // Later, because the editor cannot be reached from inside its own action.
        window.defer(cx, |window, cx| window.dispatch_action(Box::new(input::Search), cx));
    }
}

/// Moves a place as an edit moves the text around it. False if the edit changed
/// the place itself.
fn shift(span: &mut Span, start: usize, old_end: usize, new_end: usize) -> bool {
    if span.end < start || (span.end == start && old_end > start) {
        return true;
    }
    if span.start >= old_end && !(span.start == old_end && start == old_end) {
        span.start = span.start + new_end - old_end;
        span.end = span.end + new_end - old_end;
        return true;
    }
    false
}

/// The word at a place, or the sign there. An error at the end of a statement
/// belongs to its last word.
fn word_at(text: &str, at: usize) -> Option<Span> {
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let at = (0..=at.min(text.len())).rev().find(|at| text.is_char_boundary(*at))?;
    let rest = &text[at..];
    if let Some(first) = rest.chars().next().filter(|c| !c.is_whitespace()) {
        let end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
        return Some(Span::new(at, at + end.max(first.len_utf8())));
    }
    let before = text[..at].trim_end();
    let last = before.chars().next_back()?;
    let start = before.trim_end_matches(is_word).len().min(before.len() - last.len_utf8());
    Some(Span::new(start, before.len()))
}

impl Render for SqlEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = cx.look().clone();
        div()
            .id("sql-editor")
            .size_full()
            .when(self.popup.is_some(), |root| root.key_context(popup::CONTEXT))
            .on_action(cx.listener(|this, _: &popup::TakeWithTab, window, cx| {
                this.tab_or_enter(Key::Tab, window, cx);
            }))
            .on_action(cx.listener(|this, _: &popup::TakeWithEnter, window, cx| {
                this.tab_or_enter(Key::Enter, window, cx);
            }))
            .on_action(cx.listener(|this, _: &popup::Next, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &popup::Previous, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &popup::NextPage, _, cx| this.step(8, cx)))
            .on_action(cx.listener(|this, _: &popup::PreviousPage, _, cx| this.step(-8, cx)))
            .on_action(cx.listener(|this, _: &popup::Dismiss, _, cx| this.close(cx)))
            .on_action(cx.listener(Self::show))
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(Self::find))
            .capture_any_mouse_up(cx.listener(Self::mouse_up))
            .font_family(look.code_font)
            .text_size(look.code_size)
            .child(Editor::new(&self.state).h(relative(1.)).appearance(false).aria_label("Query"))
            .children(self.popup.as_ref().map(|popup| popup::draw(popup, &self.state, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Span, shift, word_at};

    #[test]
    fn an_error_has_a_word() {
        let word = |text: &str, at| word_at(text, at).map(|span| text[span.range()].to_owned());
        assert_eq!(word("SELECT nme FROM t", 7).unwrap(), "nme");
        assert_eq!(word("SELECT * FORM", 7).unwrap(), "*");
        assert_eq!(word("SELECT * FROM  ", 15).unwrap(), "FROM");
        assert_eq!(word("SELECT (", 99).unwrap(), "(");
        assert_eq!(word("é", 1).unwrap(), "é");
        assert_eq!(word("  ", 1), None);
    }

    #[test]
    fn underlines_move_with_the_text() {
        let moved = |span: (usize, usize), start, old, new| {
            let mut span = Span { start: span.0, end: span.1 };
            shift(&mut span, start, old, new).then_some((span.start, span.end))
        };
        assert_eq!(moved((10, 15), 2, 2, 5), Some((13, 18)), "typed before it");
        assert_eq!(moved((10, 15), 2, 5, 2), Some((7, 12)), "deleted before it");
        assert_eq!(moved((10, 15), 20, 20, 21), Some((10, 15)), "typed after it");
        assert_eq!(moved((10, 15), 12, 12, 13), None, "typed inside it");
        assert_eq!(moved((10, 15), 10, 10, 11), None, "typed at its start");
        assert_eq!(moved((10, 15), 15, 15, 16), None, "typed at its end");
        assert_eq!(moved((10, 15), 5, 12, 5), None, "deleted over its start");
    }
}
