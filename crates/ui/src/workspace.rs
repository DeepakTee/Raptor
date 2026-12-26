//! The main window: where everything is, and what the actions do.

mod connect;
mod define;
mod favorites;
mod history;
mod run;

use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};

use gpui_kit::{
    base::{ResizableState, h_resizable, resizable_panel, v_resizable},
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{
    Command, EventKind, FileCommand, FileEvent, JobId, ProfileId, Restored, SessionState, Settings,
    TabId, TabSession, WindowPlace,
};

use crate::{
    actions::{self, *},
    backend::Backend,
    connections::Connections,
    controls::TextButton,
    dialog::{Answered, Dialog, Reply},
    editor::SqlEditor,
    fonts,
    picker::{Closed, Item, Picker},
    results::ResultsPane,
    schema_tree::SchemaTree,
    status::{Status, status_bar},
    tabs::{TabStrip, TabsEvent},
    theme::{self, ActiveLook as _, SYSTEM},
    values::Entered,
};

pub use connect::Sheet;

/// The strip at the top, which holds the window's buttons and the tabs.
const STRIP: Pixels = px(40.);
/// Where the window's buttons end.
const LIGHTS: Pixels = px(78.);
const TREE: Pixels = px(240.);
const RESULTS: Pixels = px(260.);
/// How long after a change the layout is written.
const SETTLED: Duration = Duration::from_millis(500);
/// How long quitting may take.
const PATIENCE: Duration = Duration::from_secs(5);

/// Something the user should know, until they close it.
#[derive(Clone)]
pub struct Notice {
    text: SharedString,
}

type BuildDialog = Box<dyn FnOnce(&mut Window, &mut Context<Dialog>) -> Dialog>;

/// A question that waits for its turn.
struct Waiting {
    job: Option<JobId>,
    dialog: BuildDialog,
    answered: Answered,
}

/// The question that is open.
struct OpenDialog {
    job: Option<JobId>,
    dialog: Entity<Dialog>,
    answered: Answered,
}

/// The content of the window.
pub struct Workspace {
    focus: FocusHandle,
    tree: Entity<SchemaTree>,
    tabs: Entity<TabStrip>,
    connections: Entity<Connections>,
    dialog: Option<OpenDialog>,
    /// What had the focus before the question.
    before_dialog: Option<FocusHandle>,
    /// Questions that wait for their turn.
    questions: VecDeque<Waiting>,
    sheet: Option<Sheet>,
    before_sheet: Option<FocusHandle>,
    results: Entity<ResultsPane>,
    /// The database sessions of the tabs.
    sessions: HashMap<TabId, TabSession>,
    /// The schemas that sessions went to for one run, and their tabs did not.
    visits: HashMap<TabId, String>,
    /// The last values that each tab was given for placeholders. Never written
    /// anywhere (PAR-9).
    values: HashMap<TabId, HashMap<String, Entered>>,
    /// The app is about to end, or asks whether it may.
    leaving: bool,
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
        let problem = theme::apply(&restored.settings, window.appearance(), cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let tabs = cx.new(|cx| TabStrip::new(&restored, window, cx));
        let Restored { settings: read, session, .. } = restored;
        let (columns, halves) =
            (cx.new(|_| ResizableState::default()), cx.new(|_| ResizableState::default()));
        let connections = cx.new(Connections::new);
        let tree = cx.new(|cx| SchemaTree::new(connections.clone(), window, cx));
        let mut watching = vec![
            // A button that goes away takes the focus with it, and without a
            // focus no shortcut arrives.
            cx.on_focus_lost(window, |this, window, cx| {
                if this.picker.is_none() && this.dialog().is_none() && this.sheet.is_none() {
                    this.focus_editor(window, cx);
                } else {
                    window.focus_next(cx);
                }
            }),
            cx.observe_window_appearance(window, |this, window, cx| this.dress(window, cx)),
            cx.observe_window_bounds(window, |this, window, cx| this.remember(window, cx)),
            cx.subscribe_in(&tabs, window, |this, _, event, window, cx| {
                match event {
                    TabsEvent::Changed => this.remember(window, cx),
                    TabsEvent::Front => {
                        this.show_results(cx);
                        this.use_connection(cx);
                    }
                    TabsEvent::Closed(tab) => this.tab_closed(*tab, cx),
                    TabsEvent::Tell(text) => this.tell(text.clone(), cx),
                }
                this.ask_about_tab(window, cx);
                cx.notify();
            }),
        ];
        watching.extend(Self::watch_connections(&connections, &tree, window, cx));
        let results = cx.new(ResultsPane::new);
        watching.extend(Self::watch_runs(&results, window, cx));
        window.on_window_should_close(cx, |window, cx| {
            // The app is its window.
            window.dispatch_action(Box::new(Quit), cx);
            false
        });
        // Also when the system ends the app, such as at logout. That gives less
        // time than the action does.
        cx.on_app_quit(|this, cx| this.write_everything(cx)).detach();
        Self {
            focus,
            tree,
            tabs,
            connections,
            dialog: None,
            before_dialog: None,
            questions: VecDeque::new(),
            sheet: None,
            before_sheet: None,
            results,
            sessions: HashMap::new(),
            visits: HashMap::new(),
            values: HashMap::new(),
            leaving: false,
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

    /// The tabs.
    pub fn tabs(&self) -> &Entity<TabStrip> {
        &self.tabs
    }

    /// The editor of the tab in front.
    pub fn editor(&self, cx: &App) -> Option<Entity<SqlEditor>> {
        self.tabs.read(cx).editor().cloned()
    }

    /// The open question, if there is one.
    pub fn dialog(&self) -> Option<&Entity<Dialog>> {
        self.dialog.as_ref().map(|open| &open.dialog)
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut App) {
        let editor = self.editor(cx).map(|editor| editor.focus_handle(cx));
        editor.unwrap_or_else(|| self.focus.clone()).focus(window, cx);
    }

    // Questions

    /// Asks the user, once the questions before this one are answered.
    pub fn ask(
        &mut self,
        dialog: impl FnOnce(&mut Window, &mut Context<Dialog>) -> Dialog + 'static,
        answered: Answered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_for(None, Box::new(dialog), answered, window, cx);
    }

    /// The same, for a job that may end before the user has answered.
    fn ask_for(
        &mut self,
        job: Option<JobId>,
        dialog: BuildDialog,
        answered: Answered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.questions.push_back(Waiting { job, dialog, answered });
        self.ask_next(window, cx);
    }

    fn ask_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            return;
        }
        let Some(Waiting { job, dialog, answered }) = self.questions.pop_front() else { return };
        self.before_dialog = window.focused(cx);
        let dialog = cx.new(|cx| dialog(window, cx));
        cx.subscribe_in(&dialog, window, |this, dialog, reply: &Reply, window, cx| {
            if this.dialog.as_ref().is_none_or(|open| open.dialog != *dialog) {
                return;
            }
            let Some(answered) = this.take_dialog(window, cx) else { return };
            let reply = reply.clone();
            // Later, because the answer may change this view.
            cx.defer_in(window, move |this, window, cx| {
                window.defer(cx, move |window, cx| answered(reply, window, cx));
                this.ask_next(window, cx);
            });
        })
        .detach();
        self.dialog = Some(OpenDialog { job, dialog, answered });
        cx.notify();
    }

    /// Closes the question. Whoever calls this asks the next one.
    fn take_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Answered> {
        let OpenDialog { answered, .. } = self.dialog.take()?;
        match self.before_dialog.take() {
            Some(focus) => focus.focus(window, cx),
            None => self.focus_editor(window, cx),
        }
        cx.notify();
        Some(answered)
    }

    /// Forgets the questions of a job that has ended.
    fn withdraw(&mut self, job: JobId, window: &mut Window, cx: &mut Context<Self>) {
        self.questions.retain(|waiting| waiting.job != Some(job));
        if self.dialog.as_ref().is_some_and(|open| open.job == Some(job)) {
            self.take_dialog(window, cx);
            self.ask_next(window, cx);
        }
    }

    fn ask_about_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.tabs.read(cx);
        let Some((id, ask)) = tabs.question().filter(|_| self.dialog.is_none()) else { return };
        let title = ask.text(&tabs.all().title(id));
        let choices = ask.choices();
        let dismissal = choices.iter().position(|choice| *choice == ask.dismissal());
        let labels: Vec<_> = choices.iter().map(|choice| choice.label()).collect();
        let dialog = move |window: &mut Window, cx: &mut Context<Dialog>| {
            Dialog::new(title, labels, dismissal.unwrap_or_default(), window, cx)
        };
        let this = cx.weak_entity();
        let answered = move |reply: Reply, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.tabs.update(cx, |tabs, cx| tabs.answer(choices[reply.button], window, cx));
                this.ask_about_tab(window, cx);
            });
        };
        self.ask(dialog, std::rc::Rc::new(answered), window, cx);
    }

    // The end

    /// Writes texts and session. Done when they are on the disk.
    fn write_everything(&mut self, cx: &mut Context<Self>) -> impl Future<Output = ()> + use<> {
        let mut commands = self.tabs.update(cx, |tabs, cx| {
            tabs.store(&mut self.session, cx);
            tabs.last_words(cx)
        });
        commands.push(FileCommand::SaveSession(Box::new(self.session.clone())));
        let mut commands: Vec<_> = commands.into_iter().map(Command::File).collect();
        // The server and the tunnel should not have to notice by themselves.
        let open = self.connections.read(cx).open().into_iter();
        commands.extend(open.map(|profile| Command::Disconnect { profile }));
        Backend::finish(cx, commands)
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written = self.write_everything(cx);
        cx.spawn_in(window, async move |_, cx| {
            // A disk that does not answer must not keep the app open forever.
            let _ = written.with_timeout(PATIENCE, cx.background_executor()).await;
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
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
        let old = Box::new(self.read.settings.clone());
        change(&mut self.read.settings);
        self.dress(window, cx);
        // The user may have edited the file since it was read.
        let new = Box::new(self.read.settings.clone());
        self.file(FileCommand::SaveSettings { old, new }, window, cx);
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

    fn show_fonts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = cx.background_spawn(async { fonts::fixed_width() });
        cx.spawn_in(window, async move |this, cx| {
            let found = read.await;
            let _ = this.update_in(cx, |this, window, cx| this.pick_font(found, window, cx));
        })
        .detach();
    }

    fn pick_font(&mut self, found: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.read.settings.editor_font.trim().to_owned();
        // An empty name stands for the font that comes with the app.
        let mut names = vec![String::new()];
        if !current.is_empty() && !found.contains(&current) {
            names.push(current.clone());
        }
        names.extend(found);
        let this = cx.weak_entity();
        let items = names.into_iter().map(|name| {
            let label = if name.is_empty() { theme::CODE_FONT.into() } else { name.clone() };
            let detail = match (name == current, name.is_empty()) {
                (true, _) => "In use",
                (_, true) => "Comes with the app",
                _ => "",
            };
            let this = this.clone();
            Item::new(label, detail, move |window, cx| {
                let name = name.clone();
                let _ = this.update(cx, |this, cx| {
                    this.change_settings(|settings| settings.editor_font = name, window, cx);
                });
            })
        });
        self.pick("Choose a font", "No font has this name.", items.collect(), window, cx);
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
        self.pick_with(|window, cx| Picker::new(hint, nothing, items, window, cx), window, cx);
    }

    fn pick_with(
        &mut self,
        picker: impl FnOnce(&mut Window, &mut Context<Picker>) -> Picker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.is_none() {
            self.before = window.focused(cx);
        }
        let picker = cx.new(|cx| picker(window, cx));
        cx.subscribe_in(&picker, window, |this, picker, closed: &Closed, window, cx| {
            // A click on an item can be followed by one outside.
            if this.picker.as_ref() != Some(picker) {
                return;
            }
            this.picker = None;
            match this.before.take() {
                Some(focus) => focus.focus(window, cx),
                None => this.focus_editor(window, cx),
            }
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

    fn show_closed(&mut self, _: &ShowClosed, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        TabStrip::list_closed(window, cx, move |list, window, cx| {
            let _ = this.update(cx, |this, cx| {
                let now = std::time::SystemTime::now();
                let items = list.into_iter().map(|closed| {
                    let tabs = this.tabs.clone();
                    let age = now.duration_since(closed.closed).unwrap_or_default();
                    let detail = format!("closed {}", crate::status::words(age));
                    Item::new(closed.name, detail, move |window, cx| {
                        let path = closed.path.clone();
                        tabs.update(cx, |tabs, cx| {
                            tabs.act(window, cx, |tabs, _, _| tabs.reopen_scratch(path));
                        });
                    })
                });
                let nothing = "No query was closed in the last 30 days.";
                this.pick("Open a closed query", nothing, items.collect(), window, cx);
            });
        });
    }

    /// What the actions about tabs do.
    fn tab_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &NewTab, window, cx| {
            this.tabs.update(cx, |t, cx| t.act(window, cx, |tabs, _, _| tabs.new_tab()));
        }))
        .on_action(cx.listener(|this, _: &OpenFile, window, cx| {
            this.tabs.update(cx, |t, cx| t.choose_files(window, cx));
        }))
        .on_action(cx.listener(|this, _: &Save, window, cx| {
            this.tabs.update(cx, |t, cx| {
                t.act_on_front(window, cx, |tabs, id, texts| tabs.save(id, texts));
            });
        }))
        .on_action(cx.listener(|this, _: &SaveAs, window, cx| {
            this.tabs.update(cx, |t, cx| {
                t.act_on_front(window, cx, |tabs, id, _| tabs.ask_where(id));
            });
        }))
        .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
            this.tabs.update(cx, |t, cx| {
                t.act_on_front(window, cx, |tabs, id, texts| tabs.close(id, texts));
            });
        }))
        .on_action(cx.listener(|this, _: &CloseOtherTabs, window, cx| {
            this.tabs.update(cx, |t, cx| {
                t.act_on_front(window, cx, |tabs, id, texts| tabs.close_others(id, texts));
            });
        }))
        .on_action(cx.listener(|this, _: &ReopenTab, window, cx| {
            this.tabs.update(cx, |t, cx| t.act(window, cx, |tabs, _, _| tabs.reopen()));
        }))
        .on_action(cx.listener(|this, _: &NextTab, window, cx| {
            this.tabs.update(cx, |t, cx| t.act(window, cx, |tabs, _, _| tabs.step(true)));
        }))
        .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
            this.tabs.update(cx, |t, cx| t.act(window, cx, |tabs, _, _| tabs.step(false)));
        }))
    }

    // Layout

    fn toggle_tree(&mut self, _: &ToggleTree, window: &mut Window, cx: &mut Context<Self>) {
        self.session.tree_hidden = !self.session.tree_hidden;
        if self.session.tree_hidden && self.tree.focus_handle(cx).contains_focused(window, cx) {
            self.focus_editor(window, cx);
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
        self.tabs.update(cx, |tabs, cx| tabs.store(&mut self.session, cx));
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
            .child(self.tabs.clone())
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
            .on_action(cx.listener(Self::quit))
            .map(|root| self.run_actions(root, window, cx))
            .on_action(cx.listener(Self::show_closed))
            .on_action(cx.listener(Self::show_history))
            .on_action(cx.listener(Self::clear_history))
            .on_action(cx.listener(Self::add_favorite))
            .on_action(cx.listener(Self::show_favorites))
            .on_action(cx.listener(Self::edit_favorite))
            .on_action(cx.listener(Self::go_to_definition))
            .map(|root| self.tab_actions(root, cx))
            .map(|root| self.connection_actions(root, cx))
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                TabStrip::open_files(&this.tabs.clone(), dropped.paths().to_vec(), cx);
            }))
            .on_action(cx.listener(Self::toggle_tree))
            .on_action(cx.listener(Self::focus_tree))
            .on_action(cx.listener(|this, _: &FocusEditor, window, cx| {
                this.focus_editor(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusResults, window, cx| {
                this.results.focus_handle(cx).focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ChooseTheme, window, cx| {
                // The user may have added one just now.
                this.file(FileCommand::ReadSettings, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ChooseFont, window, cx| {
                this.show_fonts(window, cx);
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
                                    .child(resizable_panel().children(self.editor(cx)))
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
            .when_some(self.sheet.clone(), |this, sheet| {
                let left = (window.viewport_size().width - px(600.)) / 2.;
                let sheet = match sheet {
                    Sheet::Form(form) => form.into_any_element(),
                    Sheet::Details(details) => details.into_any_element(),
                    Sheet::Favorite(form) => form.into_any_element(),
                    Sheet::Values(form) => form.into_any_element(),
                };
                this.child(
                    deferred(
                        div().absolute().inset_0().occlude().child(
                            div().absolute().top(px(48.)).left(left.max(px(0.))).child(sheet),
                        ),
                    )
                    .with_priority(1),
                )
            })
            .when_some(self.dialog().cloned(), |this, dialog| {
                let left = (window.viewport_size().width - px(440.)) / 2.;
                this.child(
                    // Keeps the mouse away from everything behind it.
                    deferred(
                        div().absolute().inset_0().occlude().child(
                            div().absolute().top(px(96.)).left(left.max(px(0.))).child(dialog),
                        ),
                    )
                    .with_priority(2),
                )
            })
    }
}
