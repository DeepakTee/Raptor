//! The results. They come with M4-4.

use gpui_kit::*;

use crate::{controls::empty_state, theme::ActiveLook as _};

/// The area at the bottom.
pub struct ResultsPane {
    focus: FocusHandle,
}

impl ResultsPane {
    /// No results.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle() }
    }
}

impl Focusable for ResultsPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ResultsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("results")
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.colors().background)
            .child(empty_state("Results appear here.", vec![], cx))
    }
}
