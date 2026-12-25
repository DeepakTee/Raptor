//! The main window: where everything is, and what the actions do.

use std::time::Duration;

use gpui_kit::{
    base::{ResizableState, h_resizable, resizable_panel, v_resizable},
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{
    EventKind, FileCommand, FileEvent, Restored, SessionState, Settings, WindowPlace,
};

use crate::{
    actions::{self, *},
    backend::Backend,
    controls::TextButton,
    editor::SqlEditor,
    picker::{Closed, Item, Picker},
    results::ResultsPane,
    status::{Status, status_bar},
    theme::{self, ActiveLook as _, SYSTEM},
    tree::SchemaTree,
};

/// The strip at the top, which holds the window's buttons and the tabs.
const STRIP: Pixels = px(40.);
/// Where the window's buttons end.
const LIGHTS: Pixels = px(78.);
const TREE: Pixels = px(240.);
const RESULTS: Pixels = px(260.);
/// How long after a change the layout is written.
const SETTLED: Duration = Duration::from_millis(500);

/// Something the user should know, until they close it.
#[derive(Clone)]
pub struct Notice {
    text: SharedString,
}

/// The content of the window.
pub struct Workspace {
    focus: FocusHandle,
    tree: Entity<SchemaTree>,
    editor: Entity<SqlEditor>,
    results: Entity<ResultsPane>,
    columns: Entity<ResizableState>,
    halves: Entity<ResizableState>,
    session: SessionState,
    read: raptor_app::ReadSettings,
    status: Status,
    notice: Option<Notice>,
    picker: Option<Entity<Picker>>,
    /// What had the focus before the list opened.
    before: Option<FocusHandle>,
    saving: Option<Task<()>>,
    _watching: Vec<Subscription>,
}

/// The options for a window at its last place.
pub fn window_options(session: &SessionState, cx: &App) -> WindowOptions {
    let usual = size(px(1200.), px(800.));
    let place = session.window.filter(|w| w.width >= 400. && w.height >= 300.);
    let bounds =
        place.map(|w| Bounds::new(point(px(w.x), px(w.y)), size(px(w.width), px(w.height))));
    // The display it was on may be gone.
    let bounds = bounds
        .filter(|b| cx.displays().iter().any(|d| d.bounds().intersects(b)))
        .unwrap_or_else(|| Bounds::centered(None, usual, cx));
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(640.), px(400.))),
        titlebar: Some(TitlebarOptions {
            title: Some(raptor_app::PRODUCT_NAME.into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(13.))),
        }),
        app_owns_titlebar_drag: true,
        ..WindowOptions::default()
    }
}

impl Workspace {
    /// The window as it was the last time.
    pub fn new(restored: Restored, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Restored { settings: read, session, .. } = restored;
        let problem = theme::apply(&read, window.appearance(), cx);
        let (columns, halves) =
            (cx.new(|_| ResizableState::default()), cx.new(|_| ResizableState::default()));
        let watching = vec![
            cx.observe_window_appearance(window, |this, window, cx| this.dress(window, cx)),
            cx.observe_window_bounds(window, |this, window, cx| this.remember(window, cx)),
        ];
        let focus = cx.focus_handle();
        let editor = cx.new(|cx| SqlEditor::new(String::new(), window, cx));
        editor.focus_handle(cx).focus(window, cx);
        Self {
            focus,
            tree: cx.new(SchemaTree::new),
            editor,
            results: cx.new(ResultsPane::new),
            columns,
            halves,
            session,
            read,
            status: Status::default(),
            notice: problem.map(|text| Notice { text: text.into() }),
            picker: None,
            before: None,
            saving: None,
            _watching: watching,
        }
    }

    /// Tells the user something.
    pub fn tell(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(Notice { text: text.into() });
        cx.notify();
    }

    /// What the user is told now.
    pub fn told(&self) -> Option<SharedString> {
        self.notice.as_ref().map(|notice| notice.text.clone())
    }

    /// The open list, if there is one.
    pub fn picker(&self) -> Option<&Entity<Picker>> {
        self.picker.as_ref()
    }

    /// The editor of the current tab.
    pub fn editor(&self) -> &Entity<SqlEditor> {
        &self.editor
    }

    /// Tabs and layout as they are now.
    pub fn session(&self) -> &SessionState {
        &self.session
    }

    /// Sends a command and tells the user if it fails.
    fn file(&mut self, command: FileCommand, window: &Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        Backend::file(window, cx, command, move |event, window, cx| {
            let _ = this.update(cx, |this, cx| this.heard(event, window, cx));
        });
    }

    fn heard(&mut self, event: EventKind, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            EventKind::File(FileEvent::Settings(read)) => {
                self.read = *read;
                self.dress(window, cx);
                self.show_themes(window, cx);
            }
            EventKind::Failed(error) => self.tell(error.to_string(), cx),
            _ => {}
        }
    }

    // Looks

    fn dress(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(problem) = theme::apply(&self.read, window.appearance(), cx) {
            self.tell(problem, cx);
        }
        cx.notify();
    }

    fn change_settings(
        &mut self,
        change: impl FnOnce(&mut Settings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        change(&mut self.read.settings);
        self.dress(window, cx);
        self.file(FileCommand::SaveSettings(Box::new(self.read.settings.clone())), window, cx);
    }

    fn resize_text(&mut self, by: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.change_settings(
            |settings| {
                settings.interface_size = (settings.interface_size + by).clamp(10., 20.);
                settings.editor_size = (settings.editor_size + by).clamp(9., 28.);
            },
            window,
            cx,
        );
    }

    fn show_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.read.settings.theme.clone();
        let (themes, _) = theme::available(&self.read.themes);
        let mut names = vec![SYSTEM.to_owned()];
        names.extend(themes.iter().map(|theme| theme.name.to_string()));
        let this = cx.weak_entity();
        let items = names.into_iter().map(|name| {
            let label = if name == SYSTEM { "Like the system".into() } else { name.clone() };
            let detail = if name == current { "In use" } else { "" };
            let this = this.clone();
            Item::new(label, detail, move |window, cx| {
                let name = name.clone();
                let _ = this.update(cx, |this, cx| {
                    this.change_settings(|settings| settings.theme = name, window, cx);
                });
            })
        });
        self.pick("Choose a theme", "No theme has this name.", items.collect(), window, cx);
    }

    // Lists

    /// Opens a list above everything.
    pub fn pick(
        &mut self,
        hint: &'static str,
        nothing: &'static str,
        items: Vec<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.is_none() {
            self.before = window.focused(cx);
        }
        let picker = cx.new(|cx| Picker::new(hint, nothing, items, window, cx));
        cx.subscribe_in(&picker, window, |this, picker, closed: &Closed, window, cx| {
            // A click on an item can be followed by one outside.
            if this.picker.as_ref() != Some(picker) {
                return;
            }
            this.picker = None;
            let focus = this.before.take().unwrap_or_else(|| this.editor.focus_handle(cx));
            focus.focus(window, cx);
            cx.notify();
            if let Some(chosen) = closed.0.clone() {
                // Later, because it may change this view, and needs the focus back.
                window.defer(cx, move |window, cx| chosen(window, cx));
            }
        })
        .detach();
        self.picker = Some(picker);
        cx.notify();
    }

    fn show_palette(&mut self, _: &ShowPalette, window: &mut Window, cx: &mut Context<Self>) {
        let items = actions::ENTRIES
            .iter()
            .filter(|entry| {
                let action = (entry.action)();
                !action.partial_eq(&ShowPalette) && window.is_action_available(&*action, cx)
            })
            .map(|entry| {
                let keys = entry.keys.first().map(|keys| shown_keys(keys)).unwrap_or_default();
                Item::new(entry.name.trim_end_matches('…'), keys, |window, cx| {
                    window.dispatch_action((entry.action)(), cx);
                })
            });
        self.pick("Type a command", "No command has this name.", items.collect(), window, cx);
    }

    // Layout

    fn toggle_tree(&mut self, _: &ToggleTree, window: &mut Window, cx: &mut Context<Self>) {
        self.session.tree_hidden = !self.session.tree_hidden;
        if self.session.tree_hidden && self.tree.focus_handle(cx).contains_focused(window, cx) {
            self.editor.focus_handle(cx).focus(window, cx);
        }
        self.remember(window, cx);
        cx.notify();
    }

    fn focus_tree(&mut self, _: &FocusTree, window: &mut Window, cx: &mut Context<Self>) {
        self.session.tree_hidden = false;
        self.tree.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Writes the layout soon, once it has stopped changing.
    fn remember(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saving = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SETTLED).await;
            let _ = this.update_in(cx, |this, window, cx| this.save_session(window, cx));
        }));
    }

    fn save_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = window.window_bounds().get_bounds();
        self.session.window = Some(WindowPlace {
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
        });
        let first = |state: &Entity<ResizableState>, at: usize| {
            state.read(cx).sizes().get(at).copied().filter(|size| *size > px(0.)).map(f32::from)
        };
        if !self.session.tree_hidden {
            self.session.tree_width = first(&self.columns, 0).or(self.session.tree_width);
        }
        self.session.results_height = first(&self.halves, 1).or(self.session.results_height);
        self.file(FileCommand::SaveSession(Box::new(self.session.clone())), window, cx);
    }

    fn strip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let line = cx.colors().line;
        div()
            .id("strip")
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(STRIP)
            .pl(LIGHTS)
            .border_b_1()
            .border_color(line)
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
    }

    fn notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let Notice { text } = self.notice.clone()?;
        let colors = *cx.colors();
        let this = cx.weak_entity();
        Some(
            div()
                .id("notice")
                .test_support()
                .role(Role::Alert)
                .aria_label(text.clone())
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py_1()
                .border_t_1()
                .border_color(colors.line)
                .child(div().min_w_0().child(text))
                .child(TextButton::new("close-notice", "Close").on_click(move |_, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.notice = None;
                        cx.notify();
                    });
                })),
        )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = cx.look().clone();
        let colors = look.theme.colors;
        let tree_width = self.session.tree_width.map_or(TREE, px);
        let results_height = self.session.results_height.map_or(RESULTS, px);
        let this = cx.weak_entity();
        let resized = move |_: &Entity<ResizableState>, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.remember(window, cx));
        };
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .bg(colors.background)
            .text_color(colors.text)
            .text_size(look.size)
            .line_height(relative(1.4))
            .on_action(cx.listener(Self::show_palette))
            .on_action(cx.listener(Self::toggle_tree))
            .on_action(cx.listener(Self::focus_tree))
            .on_action(cx.listener(|this, _: &FocusEditor, window, cx| {
                this.editor.focus_handle(cx).focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusResults, window, cx| {
                this.results.focus_handle(cx).focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ChooseTheme, window, cx| {
                // The user may have added one just now.
                this.file(FileCommand::ReadSettings, window, cx);
            }))
            .on_action(cx.listener(|this, _: &BiggerText, window, cx| {
                this.resize_text(1., window, cx);
            }))
            .on_action(cx.listener(|this, _: &SmallerText, window, cx| {
                this.resize_text(-1., window, cx);
            }))
            .on_action(cx.listener(|this, _: &UsualText, window, cx| {
                let usual = Settings::default();
                this.change_settings(
                    |settings| {
                        settings.interface_size = usual.interface_size;
                        settings.editor_size = usual.editor_size;
                    },
                    window,
                    cx,
                );
            }))
            .child(self.strip(cx))
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("columns")
                        .with_state(&self.columns)
                        .on_resize(resized.clone())
                        .child(
                            resizable_panel()
                                .visible(!self.session.tree_hidden)
                                .size(tree_width)
                                .size_range(px(160.)..px(600.))
                                .child(self.tree.clone()),
                        )
                        .child(
                            resizable_panel().child(
                                v_resizable("halves")
                                    .with_state(&self.halves)
                                    .on_resize(resized)
                                    .child(resizable_panel().child(self.editor.clone()))
                                    .child(
                                        resizable_panel()
                                            .size(results_height)
                                            .size_range(px(80.)..px(2000.))
                                            .child(self.results.clone()),
                                    ),
                            ),
                        ),
                ),
            )
            .children(self.notice(cx))
            .child(status_bar(&self.status, cx))
            .when_some(self.picker.clone(), |this, picker| {
                let left = (window.viewport_size().width - px(560.)) / 2.;
                this.child(
                    deferred(div().absolute().top(px(56.)).left(left.max(px(0.))).child(picker))
                        .with_priority(1),
                )
            })
    }
}
