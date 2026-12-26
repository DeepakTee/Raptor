//! The queries that the user keeps under a name.

use std::rc::Rc;

use raptor_app::{Favorite, statement_at};

use super::*;
use crate::favorites::{FavoriteEvent, FavoriteForm, engine_label, engines};

impl Workspace {
    /// Opens the form with the selection, or with the statement at the cursor.
    pub(super) fn add_favorite(
        &mut self,
        _: &AddFavorite,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor(cx) else { return };
        // It was most likely written for the connection of its tab.
        let (profile, current_schema) = self.front_source(cx);
        let connections = self.connections.read(cx);
        let engine = profile.as_ref().and_then(|id| connections.get(id)).map(|p| p.engine.clone());
        let new = move |statement: &str| Favorite {
            engine: engine.clone(),
            ..Favorite::new("", "", statement)
        };
        let editor = editor.read(cx);
        let (text, cursor, selection) = (editor.text(cx), editor.cursor(cx), editor.selection(cx));
        if let Some(selected) = text.get(selection).filter(|text| !text.trim().is_empty()) {
            return self.open_favorite(new(selected.trim()), true, window, cx);
        }
        // Asked for again, because the editor may not know its last change yet.
        let command =
            Command::Inspect { profile, current_schema, text: text.clone(), document_version: 0 };
        let this = cx.weak_entity();
        Backend::send_in(window, cx, command, move |event, window, cx| {
            let _ = this.update(cx, |this, cx| match event {
                EventKind::Inspected(found) => {
                    let statement = statement_at(&text, &found.statements, cursor);
                    let statement = statement.map(|s| &text[s.text.range()]).unwrap_or_default();
                    this.open_favorite(new(statement), true, window, cx);
                }
                EventKind::Failed(error) => this.tell(error.to_string(), cx),
                _ => {}
            });
        });
    }

    /// Lists them. Choosing one opens it in a new tab and never runs it.
    pub(super) fn show_favorites(
        &mut self,
        _: &ShowFavorites,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hint = "Open a favorite query in a new tab";
        self.pick_favorite(hint, window, cx, |this, favorite, window, cx| {
            this.open_text(favorite.statement, window, cx);
        });
    }

    pub(super) fn edit_favorite(
        &mut self,
        _: &EditFavorite,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hint = "Edit or delete a favorite query";
        self.pick_favorite(hint, window, cx, |this, favorite, window, cx| {
            this.open_favorite(favorite, false, window, cx);
        });
    }

    fn pick_favorite(
        &mut self,
        hint: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        chosen: fn(&mut Self, Favorite, &mut Window, &mut Context<Self>),
    ) {
        let this = cx.weak_entity();
        Backend::send_in(window, cx, Command::ListFavorites, move |event, window, cx| {
            let _ = this.update(cx, |this, cx| match event {
                EventKind::Favorites(mut all) => {
                    all.sort_by_key(|favorite| favorite.name.to_lowercase());
                    let weak = cx.weak_entity();
                    let engines = engines(cx);
                    let items = all.into_iter().map(|favorite| {
                        let (this, text) = (weak.clone(), favorite.statement.clone());
                        let kind = engine_label(favorite.engine.as_deref(), &engines);
                        let note = format!("{} · {kind}", favorite.alias);
                        Item::new(favorite.name.clone(), note, move |window, cx| {
                            let favorite = favorite.clone();
                            let _ = this.update(cx, |this, cx| chosen(this, favorite, window, cx));
                        })
                        .text(&text)
                    });
                    let items: Vec<_> = items.collect();
                    let nothing = "Nothing found. Add the statement at the cursor with ⌘D.";
                    let picker = move |window: &mut Window, cx: &mut Context<Picker>| {
                        Picker::new(hint, nothing, items, window, cx).in_order()
                    };
                    this.pick_with(picker, window, cx);
                }
                EventKind::Failed(error) => this.tell(error.to_string(), cx),
                _ => {}
            });
        });
    }

    fn open_favorite(
        &mut self,
        favorite: Favorite,
        is_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sheet.is_some() {
            // It may hold something that the user has typed.
            return;
        }
        self.before_sheet = window.focused(cx);
        let source = self.front_source(cx);
        let form = cx.new(|cx| FavoriteForm::new(favorite, is_new, source, window, cx));
        cx.subscribe_in(&form, window, |this, _, event, window, cx| match event {
            FavoriteEvent::Closed { changed: false } => this.close_sheet(window, cx),
            FavoriteEvent::Closed { changed: true } => {
                let title = "Close without saving the changed query?";
                this.ask_to_close(title, ["Keep Editing", "Discard"], None, window, cx);
            }
            FavoriteEvent::Saved(alias) => {
                this.close_sheet(window, cx);
                let text = format!("Saved. Type {alias} where a statement begins to insert it.");
                this.tell(text, cx);
            }
            FavoriteEvent::Delete(favorite) => {
                let title = format!("Delete the favorite {}?", favorite.name);
                let id = Some(favorite.id.clone());
                this.ask_to_close(title, ["Cancel", "Delete"], id, window, cx);
            }
        })
        .detach();
        self.sheet = Some(Sheet::Favorite(form));
        cx.notify();
    }

    /// Asks before the form closes, and deletes the favorite if there is an id.
    fn ask_to_close(
        &mut self,
        title: impl Into<SharedString>,
        buttons: [&'static str; 2],
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = title.into();
        let dialog = move |window: &mut Window, cx: &mut Context<Dialog>| {
            Dialog::new(title, buttons, 0, window, cx)
        };
        let this = cx.weak_entity();
        let answered = move |reply: Reply, window: &mut Window, cx: &mut App| {
            if reply.button != 1 {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.close_sheet(window, cx);
                let Some(id) = id.clone() else { return };
                let this = cx.weak_entity();
                Backend::send(cx, Command::DeleteFavorite { id }, move |event, cx| {
                    if let EventKind::Failed(error) = event {
                        let _ = this.update(cx, |this, cx| this.tell(error.to_string(), cx));
                    }
                });
            });
        };
        self.ask(dialog, Rc::new(answered), window, cx);
    }

    /// The connection and the schema of the tab in front.
    pub(super) fn front_source(&self, cx: &App) -> (Option<ProfileId>, Option<String>) {
        let front = self.tabs.read(cx).active();
        (self.front_profile(cx), front.and_then(|tab| tab.schema.clone()))
    }

    /// Opens a text in a new tab, on the connection of the one in front.
    fn open_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let (profile, schema) = self.front_source(cx);
        self.tabs.update(cx, |tabs, cx| {
            tabs.act(window, cx, |tabs, _, _| tabs.new_tab_with(text, profile, schema));
        });
    }
}
