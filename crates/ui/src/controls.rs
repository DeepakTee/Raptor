//! Small parts that every screen shares.

use gpui_kit::{
    prelude::{FluentBuilder as _, *},
    *,
};

use crate::theme::{ActiveLook as _, CORNER, ROW};

pub use gpui_kit::base::input::InputEvent;
pub use gpui_kit::component::input::{Input, InputState};

/// A text field of one line.
pub fn field(state: &Entity<InputState>, cx: &App) -> Input {
    Input::new(state).h(ROW).text_size(cx.look().size)
}

/// How much a button matters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Weight {
    /// The usual one.
    #[default]
    Plain,
    /// What Enter does.
    Main,
}

/// A button with a word on it. Works with the mouse, Tab, Space and Enter.
#[derive(IntoElement)]
pub struct TextButton {
    id: ElementId,
    label: SharedString,
    weight: Weight,
    enabled: bool,
    small: bool,
    chosen: Option<bool>,
    focus: Option<FocusHandle>,
    #[allow(clippy::type_complexity)]
    click: Option<std::rc::Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl TextButton {
    /// A button.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            weight: Weight::Plain,
            enabled: true,
            small: false,
            chosen: None,
            focus: None,
            click: None,
        }
    }

    /// Makes it stand out.
    pub fn main(mut self) -> Self {
        self.weight = Weight::Main;
        self
    }

    /// Makes it fit into a line of text.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Whether it can be used.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Makes it one of several to choose from, and says whether it is chosen.
    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = Some(chosen);
        self
    }

    /// Uses this handle for the focus.
    pub fn focus(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    /// What it does.
    pub fn on_click(mut self, click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.click = Some(std::rc::Rc::new(click));
        self
    }
}

impl RenderOnce for TextButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *cx.colors();
        let own = window.use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle());
        let focus = self.focus.unwrap_or_else(|| own.read(cx).clone()).tab_stop(self.enabled);
        let focused = focus.is_focused(window);
        let main = self.weight == Weight::Main && self.enabled;
        let click = self.click.filter(|_| self.enabled);
        div()
            .id(self.id)
            .test_support()
            .role(if self.chosen.is_some() { Role::RadioButton } else { Role::Button })
            .aria_label(self.label.clone())
            .when_some(self.chosen, |this, chosen| this.aria_selected(chosen))
            .track_focus(&focus)
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(if self.small { px(20.) } else { ROW })
            .map(|this| if self.small { this.px_2() } else { this.px_3() })
            .rounded(CORNER)
            .border_1()
            .border_color(if focused || main { colors.accent } else { colors.line })
            // The usual line would be lost on a tinted bar.
            .when(self.small && !focused, |this| this.border_color(colors.muted.opacity(0.5)))
            // The accent color itself cannot show the focus on an accent button.
            .when(focused && main, |this| this.border_color(colors.text))
            .when(main, |this| this.bg(colors.accent).text_color(colors.on_accent))
            .when(!main, |this| this.text_color(colors.text))
            .when(!self.enabled, |this| this.text_color(colors.muted))
            .when(self.chosen == Some(true), |this| this.bg(colors.selection))
            .when(self.enabled && !main && self.chosen != Some(true), |this| {
                this.hover(move |style| style.bg(colors.hover))
            })
            .when_some(click, |this, click| {
                // Also hears Enter and Space while it has the focus.
                this.on_click(move |_, window, cx| click(window, cx))
            })
            .child(self.label)
    }
}

/// A switch with a label. `change` gets the new state.
pub fn toggle(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Toggle {
    Toggle { id: id.into(), label: label.into(), on, change: std::rc::Rc::new(change) }
}

/// See [`toggle`].
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    label: SharedString,
    on: bool,
    #[allow(clippy::type_complexity)]
    change: std::rc::Rc<dyn Fn(bool, &mut Window, &mut App)>,
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *cx.colors();
        let focus = window.use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle());
        let focus = focus.read(cx).clone().tab_stop(true);
        let focused = focus.is_focused(window);
        let (on, change) = (self.on, self.change);
        div()
            .id(self.id)
            .test_support()
            .role(Role::Switch)
            .aria_label(self.label.clone())
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .track_focus(&focus)
            .flex()
            .items_center()
            .gap_2()
            .h(ROW)
            .on_click(move |_, window, cx| change(!on, window, cx))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .w(px(30.))
                    .h(px(18.))
                    .p(px(2.))
                    .rounded_full()
                    .border_1()
                    .border_color(if focused { colors.text } else { colors.line })
                    .bg(if on { colors.accent } else { colors.hover })
                    .when(on, |this| this.justify_end())
                    .child(div().size(px(12.)).rounded_full().bg(if on {
                        colors.on_accent
                    } else {
                        colors.muted
                    })),
            )
            .child(self.label)
    }
}

/// A sentence in the middle of an empty area, with buttons below.
pub fn empty_state(text: impl Into<SharedString>, buttons: Vec<TextButton>, cx: &App) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .p_4()
        .text_color(cx.colors().muted)
        .child(div().text_center().child(text.into()))
        .when(!buttons.is_empty(), |this| this.child(div().flex().gap_2().children(buttons)))
}

/// A box above the rest of the window, for a list or a form.
pub fn floating(cx: &App) -> Div {
    let colors = cx.colors();
    div()
        .occlude()
        .flex()
        .flex_col()
        .bg(colors.popover)
        .text_color(colors.text)
        .border_1()
        .border_color(colors.line)
        .rounded(CORNER)
        .overflow_hidden()
}
