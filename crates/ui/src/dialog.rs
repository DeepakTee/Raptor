//! A question above the window, with a button for each answer.

use std::rc::Rc;

use gpui_kit::{base::FocusTrapElement as _, prelude::*, *};

use crate::{
    controls::{TextButton, floating},
    theme::ActiveLook as _,
};

gpui_kit::actions!(
    raptor_dialog,
    [
        /// Gives the answer that changes nothing.
        Dismiss,
        /// Moves to the next button.
        NextButton,
        /// Moves to the button before.
        PreviousButton
    ]
);

const CONTEXT: &str = "Dialog";

/// Binds its keys. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let inside = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, inside),
        KeyBinding::new("right", NextButton, inside),
        KeyBinding::new("left", PreviousButton, inside),
    ]);
}

/// The user has pressed the button with this number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pressed(pub usize);

/// A question.
pub struct Dialog {
    title: SharedString,
    details: Vec<SharedString>,
    buttons: Vec<(SharedString, FocusHandle)>,
    /// What Escape means.
    dismissal: usize,
    /// The first button is what Enter does. If not, none stands out.
    suggests: bool,
    focus: FocusHandle,
}

impl EventEmitter<Pressed> for Dialog {}

impl Focusable for Dialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.buttons.first().map_or_else(|| self.focus.clone(), |(_, focus)| focus.clone())
    }
}

impl Dialog {
    /// Asks. The first button has the focus. `dismissal` is the button that
    /// Escape means.
    pub fn new(
        title: impl Into<SharedString>,
        buttons: impl IntoIterator<Item = impl Into<SharedString>>,
        dismissal: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let buttons: Vec<_> =
            buttons.into_iter().map(|label| (label.into(), cx.focus_handle())).collect();
        let this = Self {
            title: title.into(),
            details: Vec::new(),
            dismissal,
            suggests: dismissal != 0,
            buttons,
            focus: cx.focus_handle(),
        };
        this.focus_handle(cx).focus(window, cx);
        this
    }

    /// Adds lines below the question.
    pub fn details(mut self, lines: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.details = lines.into_iter().map(Into::into).collect();
        self
    }

    /// The question.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// The buttons, from left to right.
    pub fn labels(&self) -> Vec<SharedString> {
        self.buttons.iter().map(|(label, _)| label.clone()).collect()
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.buttons.len();
        let now = self.buttons.iter().position(|(_, focus)| focus.is_focused(window));
        let next = (now.unwrap_or(0) + if forward { 1 } else { count.max(1) - 1 }) % count.max(1);
        if let Some((_, focus)) = self.buttons.get(next) {
            focus.focus(window, cx);
            cx.notify();
        }
    }
}

impl Render for Dialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.colors().muted;
        let this = cx.weak_entity();
        let buttons = self.buttons.iter().enumerate().map(|(ix, (label, focus))| {
            let this = this.clone();
            let button = TextButton::new(("answer", ix), label.clone()).focus(focus).on_click(
                move |_, cx| {
                    let _ = this.update(cx, |_, cx| cx.emit(Pressed(ix)));
                },
            );
            if ix == 0 && self.suggests { button.main() } else { button }
        });
        let buttons: Vec<_> = buttons.collect();
        floating(cx)
            .id("dialog")
            .key_context(CONTEXT)
            .w(px(440.))
            .p_4()
            .gap_3()
            .role(Role::AlertDialog)
            .aria_label(self.title.clone())
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| cx.emit(Pressed(this.dismissal))))
            .on_action(cx.listener(|this, _: &NextButton, window, cx| this.step(true, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousButton, window, cx| this.step(false, window, cx)),
            )
            .child(div().child(self.title.clone()))
            .children(self.details.iter().map(|line| div().text_color(muted).child(line.clone())))
            .child(div().flex().justify_end().gap_2().children(buttons))
            .focus_trap("dialog", &self.focus)
    }
}

/// What to do with an answer, by the number of the button.
pub type Answered = Rc<dyn Fn(usize, &mut Window, &mut App)>;
