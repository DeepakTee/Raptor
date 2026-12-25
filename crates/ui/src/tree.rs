//! The schema tree. Its content comes with M3-5.

use gpui_kit::*;

use crate::{controls::empty_state, theme::ActiveLook as _};

/// The area on the left.
pub struct SchemaTree {
    focus: FocusHandle,
}

impl SchemaTree {
    /// An empty tree.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle() }
    }
}

impl Focusable for SchemaTree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SchemaTree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("tree")
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.colors().panel)
            .child(empty_state("No connection.", vec![], cx))
    }
}
