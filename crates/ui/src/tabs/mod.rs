//! The tabs: the strip at the top, and an editor for each tab. The rules are in
//! `app`; this does the steps they ask for.

use std::{collections::HashMap, path::PathBuf, time::Instant};

use gpui_kit::{
    component::menu::ContextMenuExt as _,
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{
    Ask, Choice, EventKind, FileCommand, FileEvent, ProfileId, Restored, SessionState, Step, Tab,
    TabId, Tabs, Texts,
};

use crate::{
    actions::{CloseOtherTabs, CloseTab, NewTab, SaveAs},
    backend::Backend,
    editor::{EditorEvent, SqlEditor},
    theme::{ActiveLook as _, CORNER},
};

/// What the window has to know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabsEvent {
    /// The session is not as it was written last.
    Changed,
    /// Another tab is in front, or it has another connection.
    Front,
    /// A tab was closed for good.
    Closed(TabId),
    /// Tell the user.
    Tell(SharedString),
}

/// A tab's text: in an editor once the tab was shown.
enum Page {
    Text(String),
    Editor(Entity<SqlEditor>),
}

/// All tabs of the window.
pub struct TabStrip {
    tabs: Tabs,
    pages: HashMap<TabId, Page>,
    window: AnyWindowHandle,
    /// The tab that was in front the last time.
    front: Option<TabId>,
    keeping: Option<Task<()>>,
    scroll: ScrollHandle,
}

impl EventEmitter<TabsEvent> for TabStrip {}

/// A tab on its way to another place.
#[derive(Clone)]
struct Dragged {
    id: TabId,
    title: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors();
        div()
            .px_3()
            .py_1()
            .rounded(CORNER)
            .border_1()
            .border_color(colors.line)
            .bg(colors.popover)
            .text_color(colors.text)
            .text_size(cx.look().size)
            .child(self.title.clone())
    }
}

impl TabStrip {
    /// The tabs of the last time.
    pub fn new(restored: &Restored, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tabs, steps) = Tabs::restore(restored, cx.background_executor().now());
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let steps = this.tabs.check_all();
                this.perform(steps, window, cx);
            }
        })
        .detach();
        let mut this = Self {
            tabs,
            pages: HashMap::new(),
            window: window.window_handle(),
            front: None,
            keeping: None,
            scroll: ScrollHandle::new(),
        };
        this.perform(steps, window, cx);
        this
    }

    /// The tab in front.
    pub fn active(&self) -> Option<&Tab> {
        self.tabs.active()
    }

    /// Every tab.
    pub fn all(&self) -> &Tabs {
        &self.tabs
    }

    /// The editor of the tab in front. There is none for a moment while the
    /// first file is made.
    pub fn editor(&self) -> Option<&Entity<SqlEditor>> {
        match self.pages.get(&self.tabs.active()?.id)? {
            Page::Editor(editor) => Some(editor),
            Page::Text(_) => None,
        }
    }

    /// The editor of a tab, if it was in front once.
    pub fn editor_of(&self, id: TabId) -> Option<&Entity<SqlEditor>> {
        match self.pages.get(&id)? {
            Page::Editor(editor) => Some(editor),
            Page::Text(_) => None,
        }
    }

    /// The names on the tabs.
    pub fn titles(&self) -> Vec<String> {
        self.tabs.all().iter().map(|tab| self.tabs.title(tab.id)).collect()
    }

    /// The question about a tab, if there is one.
    pub fn question(&self) -> Option<(TabId, Ask)> {
        self.tabs.question()
    }

    /// Lets the rules change something, and does what they ask for.
    pub fn act(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Tabs, Instant, Texts<'_>) -> Vec<Step>,
    ) {
        let steps = self.with(cx, change);
        self.perform(steps, window, cx);
    }

    fn with<R>(&mut self, cx: &App, change: impl FnOnce(&mut Tabs, Instant, Texts<'_>) -> R) -> R {
        let pages = &self.pages;
        let texts = |id: TabId| match pages.get(&id) {
            Some(Page::Editor(editor)) => editor.read(cx).text(cx),
            Some(Page::Text(text)) => text.clone(),
            None => String::new(),
        };
        change(&mut self.tabs, cx.background_executor().now(), &texts)
    }

    /// The same for what needs the tab in front.
    pub fn act_on_front(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Tabs, TabId, Texts<'_>) -> Vec<Step>,
    ) {
        let Some(id) = self.tabs.active().map(|tab| tab.id) else { return };
        self.act(window, cx, |tabs, _, texts| change(tabs, id, texts));
    }

    /// Opens files from outside the window, such as from the Finder.
    pub fn open_files(this: &Entity<Self>, files: Vec<PathBuf>, cx: &mut App) {
        let (this, window) = (this.clone(), this.read(cx).window);
        // Later, because the window may be in use now.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| this.act(window, cx, |tabs, _, _| tabs.open(&files)));
            });
        });
    }

    /// The user has answered the question.
    pub fn answer(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |tabs, now, texts| tabs.answer(choice, now, texts));
    }

    /// Chooses the connection and schema of the tab in front.
    pub fn connect(
        &mut self,
        profile: Option<ProfileId>,
        schema: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.tabs.active().map(|tab| tab.id) {
            self.connect_tab(id, profile, schema, cx);
        }
    }

    /// The session of a tab has another schema now, such as after `USE`.
    pub fn follow_schema(&mut self, id: TabId, schema: String, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(id) else { return };
        if tab.schema.as_ref() != Some(&schema) {
            let profile = tab.profile.clone();
            self.connect_tab(id, profile, Some(schema), cx);
        }
    }

    /// What the session of a tab does now. Closing the tab asks about it.
    pub fn set_busy(&mut self, id: TabId, running: Option<bool>, transaction: Option<bool>) {
        if let Some(running) = running {
            self.tabs.set_running(id, running);
        }
        if let Some(transaction) = transaction {
            self.tabs.set_transaction(id, transaction);
        }
    }

    fn connect_tab(
        &mut self,
        id: TabId,
        profile: Option<ProfileId>,
        schema: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.tabs.connect(id, profile.clone(), schema.clone());
        if let Some(Page::Editor(editor)) = self.pages.get(&id) {
            editor.update(cx, |editor, cx| editor.set_source(profile, schema, cx));
        }
        cx.emit(TabsEvent::Front);
        cx.emit(TabsEvent::Changed);
        cx.notify();
    }

    /// Writes the tabs into a session.
    pub fn store(&mut self, session: &mut SessionState, cx: &App) {
        for (id, page) in &self.pages {
            if let Page::Editor(editor) = page {
                let editor = editor.read(cx);
                self.tabs.put_cursor(*id, editor.cursor(cx), editor.first_line(cx));
            }
        }
        self.tabs.store(session);
    }

    /// The commands that write every text that is not written, for the end of
    /// the app.
    pub fn last_words(&mut self, cx: &App) -> Vec<FileCommand> {
        let steps = self.with(cx, |tabs, _, texts| tabs.keep_all(texts));
        let commands = steps.into_iter().filter_map(|step| match step {
            Step::Send(command, _) => Some(*command),
            _ => None,
        });
        commands.collect()
    }

    fn perform(&mut self, steps: Vec<Step>, window: &mut Window, cx: &mut Context<Self>) {
        for step in steps {
            match step {
                Step::Send(command, why) => {
                    let this = cx.weak_entity();
                    Backend::file(window, cx, *command, move |event, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.act(window, cx, |tabs, now, texts| {
                                tabs.heard(&why, event, now, texts)
                            });
                        });
                    });
                }
                Step::Load(id, text) => match self.pages.get(&id) {
                    Some(Page::Editor(editor)) => {
                        editor.clone().update(cx, |editor, cx| editor.load(text, window, cx));
                    }
                    _ => {
                        self.pages.insert(id, Page::Text(text));
                    }
                },
                Step::Drop(id) => {
                    self.pages.remove(&id);
                    cx.emit(TabsEvent::Closed(id));
                }
                Step::AskWhere { tab, folder, name } => {
                    self.ask_where(tab, folder, &name, window, cx)
                }
                Step::Tell(text) => cx.emit(TabsEvent::Tell(text.into())),
            }
        }
        self.show_front(window, cx);
        self.keep_later(window, cx);
        cx.emit(TabsEvent::Changed);
        cx.notify();
    }

    fn ask_where(
        &self,
        tab: TabId,
        folder: Option<PathBuf>,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = folder.or_else(std::env::home_dir).unwrap_or_default();
        let answer = cx.prompt_for_new_path(&folder, Some(name));
        cx.spawn_in(window, async move |this, cx| {
            let path = answer.await.ok().and_then(Result::ok).flatten();
            let _ = this.update_in(cx, |this, window, cx| {
                this.act(window, cx, |tabs, _, texts| tabs.save_as(tab, path, texts));
            });
        })
        .detach();
    }

    /// Makes the editor of the tab in front, and moves the focus there if
    /// another tab was in front before.
    fn show_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active() else { return };
        let (id, read_only) = (tab.id, tab.read_only);
        if let Some(Page::Text(text)) = self.pages.get_mut(&id) {
            let text = std::mem::take(text);
            let (cursor, line) = (tab.cursor, tab.first_line);
            let (profile, schema) = (tab.profile.clone(), tab.schema.clone());
            let editor = cx.new(|cx| {
                let mut editor = SqlEditor::new(text, window, cx);
                editor.set_source(profile, schema, cx);
                editor.select(cursor..cursor, cx);
                if line > 0 {
                    editor.scroll_to(line, window);
                }
                editor
            });
            cx.subscribe_in(&editor, window, move |this, _, event, window, cx| match event {
                EditorEvent::Changed => {
                    this.tabs.changed(id, cx.background_executor().now());
                    this.keep_later(window, cx);
                    cx.notify();
                }
                EditorEvent::Moved => cx.emit(TabsEvent::Changed),
            })
            .detach();
            self.pages.insert(id, Page::Editor(editor));
        }
        let Some(editor) = self.editor().cloned() else { return };
        editor.update(cx, |editor, cx| editor.set_read_only(read_only, cx));
        if self.front.replace(id) != Some(id) {
            editor.focus_handle(cx).focus(window, cx);
            if let Some(place) = self.tabs.all().iter().position(|tab| tab.id == id) {
                self.scroll.scroll_to_item(place);
            }
            cx.emit(TabsEvent::Front);
        }
    }

    /// Writes texts when their time has come.
    fn keep_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(due) = self.tabs.due() else {
            self.keeping = None;
            return;
        };
        let rest = due.saturating_duration_since(cx.background_executor().now());
        self.keeping = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(rest).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.act(window, cx, |tabs, now, texts| tabs.keep(now, texts));
            });
        }));
    }

    /// Asks for files to open.
    pub fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options =
            PathPromptOptions { files: true, directories: false, multiple: true, prompt: None };
        let answer = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let Some(files) = answer.await.ok().and_then(Result::ok).flatten() else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                this.act(window, cx, |tabs, _, _| tabs.open(&files));
            });
        })
        .detach();
    }

    /// Lists the closed scratch files. `found` gets their paths and names.
    pub fn list_closed(
        window: &Window,
        cx: &mut App,
        mut found: impl FnMut(Vec<raptor_app::ClosedScratch>, &mut Window, &mut App) + 'static,
    ) {
        Backend::file(window, cx, FileCommand::ListClosed, move |event, window, cx| {
            if let EventKind::File(FileEvent::Closed(list)) = event {
                found(list, window, cx);
            }
        });
    }

    fn tab(&self, tab: &Tab, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = *cx.colors();
        let id = tab.id;
        let front = self.tabs.active().is_some_and(|active| active.id == id);
        let title = SharedString::from(self.tabs.title(id));
        let spoken =
            if tab.unsaved { format!("{title}, unsaved changes") } else { title.to_string() };
        let this = cx.weak_entity();
        let group = SharedString::from(format!("tab-{}", id.0));
        let button = div()
            .id(("close", id.0))
            .role(Role::Button)
            .aria_label(format!("Close {title}"))
            .flex()
            .items_center()
            .justify_center()
            .size(px(16.))
            .rounded(px(4.))
            .hover(move |style| style.bg(colors.line))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.act(window, cx, |tabs, _, texts| tabs.close(id, texts));
            }))
            .child(
                svg()
                    .path("icons/close.svg")
                    .size(px(12.))
                    .text_color(colors.muted)
                    .when(tab.unsaved, |icon| icon.invisible())
                    .group_hover(group.clone(), |icon| icon.visible()),
            )
            .when(tab.unsaved, |button| {
                button.child(
                    div()
                        .absolute()
                        .size(px(7.))
                        .rounded_full()
                        .bg(colors.accent)
                        .group_hover(group.clone(), |dot| dot.invisible()),
                )
            });
        div()
            .id(("tab", id.0))
            .test_support()
            .group(group)
            .role(Role::Tab)
            .aria_label(spoken)
            .aria_selected(front)
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h_full()
            .max_w(px(240.))
            .pl_3()
            .pr_2()
            .border_b_2()
            .border_color(if front { colors.accent } else { transparent_black() })
            .text_color(if front { colors.text } else { colors.muted })
            .when(!front, |this| this.hover(move |style| style.text_color(colors.text)))
            .child(div().truncate().child(title.clone()))
            .child(button)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    this.act(window, cx, |tabs, _, texts| tabs.close(id, texts));
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                // The menu's actions are about the tab in front.
                cx.listener(move |this, _, window, cx| {
                    this.act(window, cx, |tabs, _, _| tabs.select(id));
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.act(window, cx, |tabs, _, _| tabs.select(id));
            }))
            .on_drag(Dragged { id, title }, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .drag_over::<Dragged>(move |style, _, _, _| style.bg(colors.hover))
            .on_drop(move |dragged: &Dragged, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.tabs.move_to(dragged.id, id);
                    cx.emit(TabsEvent::Changed);
                    cx.notify();
                });
            })
            .context_menu(|menu, _, _| {
                menu.menu("Close Tab", Box::new(CloseTab))
                    .menu("Close Other Tabs", Box::new(CloseOtherTabs))
                    .separator()
                    .menu("Save As…", Box::new(SaveAs))
            })
    }
}

impl Render for TabStrip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *cx.colors();
        let tabs: Vec<_> = self.tabs.all().iter().map(|tab| self.tab(tab, cx)).collect();
        div()
            .flex()
            .h_full()
            .min_w_0()
            .flex_1()
            .items_center()
            .child(
                div()
                    .id("tabs")
                    .role(Role::TabList)
                    .flex()
                    .h_full()
                    .min_w_0()
                    .overflow_x_scroll()
                    .track_scroll(&self.scroll)
                    .children(tabs),
            )
            .child(
                div()
                    .id("new-tab")
                    .test_support()
                    .role(Role::Button)
                    .aria_label("New Tab")
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .size(px(24.))
                    .mx_1()
                    .rounded(CORNER)
                    .hover(move |style| style.bg(colors.hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(NewTab), cx))
                    .child(svg().path("icons/plus.svg").size(px(14.)).text_color(colors.muted)),
            )
    }
}
