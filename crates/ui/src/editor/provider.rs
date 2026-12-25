//! Connects the kit's editor to our completion (UI-2).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gpui_kit::{
    App, Result, Task, WeakEntity, Window,
    component::input::{CompletionProvider, Rope},
};
use lsp_types::{
    CompletionContext, CompletionResponse, InlineCompletionContext, InlineCompletionItem,
    InlineCompletionResponse,
};
use raptor_app::CompletionTrigger;

use super::{
    SqlEditor,
    highlight::{Mark, Parts},
};

/// The gray text for one place.
#[derive(Default)]
enum Inline {
    #[default]
    Nothing,
    /// The engine is still thinking. Somebody may wait already.
    Pending(usize, Option<async_channel::Sender<Option<String>>>),
    Ready(usize, String),
}

/// What our editor and the kit's both need, while either is being changed.
#[derive(Default)]
pub(super) struct Shared {
    /// Our list is open.
    pub open: Cell<bool>,
    /// The colors of the text.
    pub colored: Parts,
    /// What runs now.
    pub mark: Mark,
    inline: RefCell<Inline>,
}

impl Shared {
    /// The engine was asked about this place.
    pub fn expect(&self, cursor: usize) {
        // Whoever waits for the last answer gets nothing.
        *self.inline.borrow_mut() = Inline::Pending(cursor, None);
    }

    /// The engine has answered.
    pub fn answer(&self, cursor: usize, text: Option<String>) {
        let mut inline = self.inline.borrow_mut();
        let Inline::Pending(place, waiting) = &*inline else { return };
        if *place != cursor {
            return;
        }
        if let Some(waiting) = waiting {
            let _ = waiting.try_send(text);
            *inline = Inline::Nothing;
        } else {
            *inline = text.map_or(Inline::Nothing, |text| Inline::Ready(cursor, text));
        }
    }
}

pub(super) struct Provider {
    editor: WeakEntity<SqlEditor>,
    shared: Rc<Shared>,
}

impl Provider {
    pub fn new(editor: WeakEntity<SqlEditor>, shared: Rc<Shared>) -> Self {
        Self { editor, shared }
    }
}

fn gray(text: Option<String>) -> InlineCompletionResponse {
    let item = text.map(|text| InlineCompletionItem {
        insert_text: text,
        filter_text: None,
        range: None,
        command: None,
        insert_text_format: None,
    });
    InlineCompletionResponse::Array(item.into_iter().collect())
}

impl CompletionProvider for Provider {
    /// Always answers with nothing, so that the kit's own list never opens: it
    /// loses the selection when it is updated (UI-5).
    fn completions(
        &self,
        text: &Rope,
        cursor: usize,
        _: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let text = text.clone();
        let _ = self.editor.update(cx, |editor, cx| {
            editor.ask(text, cursor, CompletionTrigger::Typed, false, cx);
        });
        Task::ready(Ok(CompletionResponse::Array(Vec::new())))
    }

    fn inline_completion(
        &self,
        _: &Rope,
        cursor: usize,
        _: InlineCompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<InlineCompletionResponse>> {
        let mut inline = self.shared.inline.borrow_mut();
        match &mut *inline {
            Inline::Pending(place, waiting) if *place == cursor => {
                let (sender, answer) = async_channel::bounded(1);
                *waiting = Some(sender);
                cx.background_executor()
                    .spawn(async move { Ok(gray(answer.recv().await.ok().flatten())) })
            }
            Inline::Ready(place, text) if *place == cursor => {
                let text = Some(std::mem::take(text));
                *inline = Inline::Nothing;
                Task::ready(Ok(gray(text)))
            }
            _ => Task::ready(Ok(gray(None))),
        }
    }

    /// The answer decides when gray text appears, not a pause (UI-4).
    fn inline_completion_debounce(&self) -> Duration {
        Duration::ZERO
    }

    /// The engine knows best where a list makes sense. Here it only matters that
    /// somebody typed: not after pasting, and after deleting only if a list is
    /// open already.
    fn is_completion_trigger(&self, _: usize, new: &str, _: &mut App) -> bool {
        let mut letters = new.chars();
        match (letters.next(), letters.next()) {
            (None, _) => self.shared.open.get(),
            (Some(letter), None) => letter != '\n',
            _ => false,
        }
    }
}
