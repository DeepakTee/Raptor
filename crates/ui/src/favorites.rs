//! The form for a favorite query.

use gpui_kit::{base::FocusTrapElement as _, prelude::*, *};
use raptor_app::{Command, EventKind, Favorite, FavoriteProblem, ProfileId, ServiceError};

use crate::{
    actions::{Run, RunFile, Save},
    backend::Backend,
    controls::{InputEvent, InputState, TextButton, field, floating},
    editor::SqlEditor,
    theme::ActiveLook as _,
};

gpui_kit::actions!(
    raptor_favorite,
    [
        /// Closes the form without saving.
        Dismiss
    ]
);

const CONTEXT: &str = "FavoriteForm";

/// Binds its keys. Call it after `gpui_kit::init`, and before the editor's, so
/// that Escape closes a list of suggestions first.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some("FavoriteForm > Input")),
    ]);
}

/// The kinds of database, by the name that profiles use, and what to call them.
pub(crate) fn engines(cx: &App) -> Vec<(String, SharedString)> {
    let engines = Backend::service(cx).engines().into_iter();
    engines.map(|(name, can)| (name, can.display_name.into())).collect()
}

/// What to call the kind of database that a favorite is for.
pub(crate) fn engine_label(
    engine: Option<&str>,
    engines: &[(String, SharedString)],
) -> SharedString {
    let Some(engine) = engine else { return "All databases".into() };
    let known = engines.iter().find(|(name, _)| name == engine);
    known.map_or_else(|| engine.to_owned().into(), |(_, label)| label.clone())
}

/// What the window has to do.
pub enum FavoriteEvent {
    /// The form is done. `changed` if a query would be lost that was edited here.
    Closed {
        /// See above.
        changed: bool,
    },
    /// The query is kept under this alias.
    Saved(String),
    /// The user wants to delete it.
    Delete(Favorite),
}

/// The form.
pub struct FavoriteForm {
    /// The favorite as it was.
    base: Favorite,
    /// The kinds of database, by the name that profiles use, and what to call them.
    engines: Vec<(String, SharedString)>,
    is_new: bool,
    name: Entity<InputState>,
    alias: Entity<InputState>,
    query: Entity<SqlEditor>,
    problem: Option<ServiceError>,
    saving: bool,
    focus: FocusHandle,
}

impl EventEmitter<FavoriteEvent> for FavoriteForm {}

impl FavoriteForm {
    /// The form for a favorite. Names in its query are looked up in `source`.
    pub fn new(
        favorite: Favorite,
        is_new: bool,
        source: (Option<ProfileId>, Option<String>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut input = |text: &str, hint: &'static str| {
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder(hint).default_value(text.to_owned())
            });
            cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.problem = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.save(cx),
                _ => {}
            })
            .detach();
            input
        };
        let name = input(&favorite.name, "Orders of the last week");
        let alias = input(&favorite.alias, "The word to type for it, such as lastweek");
        let query = cx.new(|cx| {
            let mut editor = SqlEditor::new(favorite.statement.clone(), window, cx);
            editor.set_source(source.0, source.1, cx);
            editor
        });
        name.update(cx, |input, cx| input.focus(window, cx));
        Self {
            base: favorite,
            engines: engines(cx),
            is_new,
            name,
            alias,
            query,
            problem: None,
            saving: false,
            focus: cx.focus_handle(),
        }
    }

    /// The favorite as the form has it.
    pub fn favorite(&self, cx: &App) -> Favorite {
        Favorite {
            name: self.name.read(cx).value().to_string(),
            alias: self.alias.read(cx).value().to_string(),
            statement: self.query.read(cx).text(cx),
            ..self.base.clone()
        }
    }

    /// The editor with the query.
    pub fn query(&self) -> &Entity<SqlEditor> {
        &self.query
    }

    /// Chooses the kind of database it is offered for. `None` is all of them.
    pub fn choose_engine(&mut self, engine: Option<String>, cx: &mut Context<Self>) {
        self.base.engine = engine;
        cx.notify();
    }

    /// The kinds of database. One that this version does not know stays a choice,
    /// so that the form never changes it silently.
    fn engine_row(&self, cx: &mut Context<Self>) -> Div {
        let mut choices = vec![(None, engine_label(None, &self.engines))];
        choices
            .extend(self.engines.iter().map(|(name, label)| (Some(name.clone()), label.clone())));
        if !choices.iter().any(|(engine, _)| *engine == self.base.engine) {
            let label = engine_label(self.base.engine.as_deref(), &self.engines);
            choices.push((self.base.engine.clone(), label));
        }
        let buttons = choices.into_iter().map(|(engine, label)| {
            let this = cx.weak_entity();
            let id =
                SharedString::from(format!("engine-{}", engine.as_deref().unwrap_or_default()));
            TextButton::new(id, label).chosen(engine == self.base.engine).on_click(move |_, cx| {
                let _ = this.update(cx, |this, cx| this.choose_engine(engine.clone(), cx));
            })
        });
        let buttons = div().flex().flex_wrap().gap_2().children(buttons);
        self.row("For", buttons, false, cx)
    }

    /// Why it was not saved.
    pub fn problem(&self) -> Option<String> {
        self.problem.as_ref().map(ToString::to_string)
    }

    /// Keeps the query.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        (self.saving, self.problem) = (true, None);
        let favorite = self.favorite(cx);
        let alias = favorite.alias.trim().to_owned();
        let this = cx.weak_entity();
        let command = Command::SaveFavorite { favorite: Box::new(favorite) };
        Backend::send(cx, command, move |event, cx| {
            let _ = this.update(cx, |this, cx| {
                match event {
                    EventKind::Finished { .. } => cx.emit(FavoriteEvent::Saved(alias.clone())),
                    EventKind::Failed(error) => {
                        (this.saving, this.problem) = (false, Some(error));
                    }
                    _ => {}
                }
                cx.notify();
            });
        });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let changed = self.query.read(cx).text(cx) != self.base.statement;
        cx.emit(FavoriteEvent::Closed { changed });
    }

    fn row(&self, label: &'static str, input: impl IntoElement, wrong: bool, cx: &App) -> Div {
        let colors = cx.colors();
        let problem = self.problem().filter(|_| wrong);
        div()
            .flex()
            .gap_3()
            .child(div().w(px(60.)).flex_shrink_0().pt_1().text_color(colors.muted).child(label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(input)
                    .children(problem.map(|text| div().text_color(colors.error).child(text))),
            )
    }
}

impl Render for FavoriteForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *cx.colors();
        let wrong = match &self.problem {
            Some(ServiceError::BadFavorite(problem)) => Some(*problem),
            _ => None,
        };
        let weak = cx.weak_entity();
        let button = |id: &'static str, label, act: fn(&mut Self, &mut Context<Self>)| {
            let this = weak.clone();
            TextButton::new(id, label).on_click(move |_, cx| {
                let _ = this.update(cx, act);
            })
        };
        let delete = (!self.is_new).then(|| {
            button("delete", "Delete…", |this, cx| {
                cx.emit(FavoriteEvent::Delete(this.base.clone()));
            })
        });
        let bad_alias =
            matches!(wrong, Some(FavoriteProblem::BadAlias | FavoriteProblem::AliasTaken));
        let elsewhere = self.problem().filter(|_| wrong.is_none());
        let title = if self.is_new { "Add to Favorites" } else { "Edit Favorite" };
        let height = (window.viewport_size().height - px(370.)).clamp(px(100.), px(260.));
        let query = div()
            .h(height)
            .border_1()
            .border_color(colors.line)
            .bg(colors.background)
            .child(self.query.clone());
        floating(cx)
            .id("favorite-form")
            .key_context(CONTEXT)
            .role(Role::Dialog)
            .aria_label(title)
            .w(px(600.))
            .p_4()
            .gap_3()
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.close(cx)))
            // These would reach the tab behind the form.
            .on_action(cx.listener(|this, _: &Save, _, cx| this.save(cx)))
            .on_action(cx.listener(|this, _: &Run, _, cx| this.save(cx)))
            .on_action(cx.listener(|this, _: &RunFile, _, cx| this.save(cx)))
            .child(div().child(title))
            .child(self.row(
                "Name",
                field(&self.name, cx).aria_label("Name"),
                wrong == Some(FavoriteProblem::NoName),
                cx,
            ))
            .child(self.row("Alias", field(&self.alias, cx).aria_label("Alias"), bad_alias, cx))
            .child(self.engine_row(cx))
            .child(self.row("Query", query, wrong == Some(FavoriteProblem::NoStatement), cx))
            .children(elsewhere.map(|text| div().text_color(colors.error).child(text)))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .children(delete)
                    .child(div().flex_1())
                    .child(button("cancel", "Cancel", Self::close))
                    .child(button("save", "Save", Self::save).main()),
            )
            .focus_trap("favorite-form", &self.focus)
    }
}
