//! What the window does about connections: which one the tab in front uses, the
//! form, and what the service asks while connecting.

use raptor_app::{Answer, JobId, Question, Secret, SecretKind, catalog::ObjectName};

use super::*;
use crate::{
    connections::{ConnectionForm, Connections, ConnectionsEvent, FormEvent},
    favorites::FavoriteForm,
    results::{counted, sized},
    schema_tree::{Closed as DetailsClosed, Details, TreeEvent, relations},
    status::Link,
    values::ValuesForm,
};

/// A panel above everything but questions.
#[derive(Clone)]
pub enum Sheet {
    /// The form for a connection.
    Form(Entity<ConnectionForm>),
    /// A closer look at an object.
    Details(Entity<Details>),
    /// The form for a favorite query.
    Favorite(Entity<FavoriteForm>),
    /// The form for the values of a statement.
    Values(Entity<ValuesForm>),
}

impl Workspace {
    pub(super) fn watch_connections(
        connections: &Entity<Connections>,
        tree: &Entity<SchemaTree>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        vec![
            cx.subscribe_in(connections, window, |this, _, event, window, cx| {
                match event {
                    ConnectionsEvent::Changed => this.use_connection(cx),
                    ConnectionsEvent::Asked(job, question) => {
                        this.ask_while_connecting(*job, question.clone(), window, cx);
                    }
                    ConnectionsEvent::Ended(job) => this.withdraw(*job, window, cx),
                    ConnectionsEvent::Tell(text) => this.tell(text.clone(), cx),
                    ConnectionsEvent::KeyChanged(why) => {
                        this.warn_about_key(why.clone(), window, cx)
                    }
                }
                cx.notify();
            }),
            cx.subscribe_in(tree, window, |this, _, event, window, cx| match event {
                TreeEvent::Tell(text) => this.tell(text.clone(), cx),
                TreeEvent::Details { profile, schema, object } => {
                    let what = (profile.clone(), schema.clone(), object.clone(), None);
                    // The tree had the focus, and gets it back.
                    let back = Some(this.tree.focus_handle(cx));
                    this.open_details(what, back, window, cx);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.refresh_on_focus(cx);
                }
            }),
            // The tunnel would be dead after the sleep, and nobody would notice
            // for a while.
            cx.on_system_sleep(|cx| {
                Backend::send(cx, Command::Suspend, |_, _| {});
            }),
        ]
    }

    /// Shows an object, and one of its columns if that is what the user asked for.
    /// `back` gets the focus in the end.
    pub(super) fn open_details(
        &mut self,
        (profile, schema, object, column): (ProfileId, String, ObjectName, Option<String>),
        back: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let details = cx.new(|cx| Details::new(profile, schema, object, column, window, cx));
        cx.subscribe_in(&details, window, |this, _, _: &DetailsClosed, window, cx| {
            this.close_sheet(window, cx);
        })
        .detach();
        self.before_sheet = back;
        self.sheet = Some(Sheet::Details(details));
        cx.notify();
    }

    /// The connections.
    pub fn connections(&self) -> &Entity<Connections> {
        &self.connections
    }

    /// The tree.
    pub fn tree(&self) -> &Entity<SchemaTree> {
        &self.tree
    }

    /// The open panel, if there is one.
    pub fn sheet(&self) -> Option<&Sheet> {
        self.sheet.as_ref()
    }

    /// The line at the bottom.
    pub fn status(&self) -> &Status {
        &self.status
    }

    fn refresh_on_focus(&self, cx: &mut Context<Self>) {
        let tabs = self.tabs.read(cx);
        let Some((profile, schema)) =
            tabs.active().and_then(|tab| Some((tab.profile.clone()?, tab.schema.clone()?)))
        else {
            return;
        };
        Backend::send(cx, Command::WindowFocused { profile, schema }, |_, _| {});
    }

    /// Shows the connection of the tab in front, and connects it if that was
    /// not tried since the start.
    pub(super) fn use_connection(&mut self, cx: &mut Context<Self>) {
        let tab = self.tabs.read(cx).active();
        let (id, schema) =
            tab.map(|tab| (tab.profile.clone(), tab.schema.clone())).unwrap_or_default();
        let connections = self.connections.read(cx);
        let profile = id.as_ref().and_then(|id| connections.get(id)).cloned();
        let state = id.as_ref().map(|id| connections.state(id)).unwrap_or_default();
        let fresh = id.clone().filter(|id| profile.is_some() && !connections.was_tried(id));
        self.status = Status {
            profile,
            link: state.link,
            schema: schema.clone(),
            refreshed: state.refreshed,
            stale: state.stale,
            transaction: self.status.transaction,
            result: self.status.result.clone(),
        };
        self.tree.update(cx, |tree, cx| tree.show(id, schema, cx));
        if let Some(id) = fresh {
            Connections::connect(&self.connections, &id, cx);
        }
        cx.notify();
    }

    pub(super) fn front_profile(&self, cx: &App) -> Option<ProfileId> {
        let id = self.tabs.read(cx).active()?.profile.clone()?;
        self.connections.read(cx).get(&id).is_some().then_some(id)
    }

    // Questions while connecting

    pub(super) fn ask_while_connecting(
        &mut self,
        job: JobId,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.connections.read(cx).of_job(job).map(|profile| profile.name.clone());
        let name = name.map(|name| format!("Connection: {name}"));
        let asked = question.clone();
        let pinned = self.results.read(cx).pinned(cx);
        let dialog = move |window: &mut Window, cx: &mut Context<Dialog>| match asked {
            Question::HostKey { message, fingerprint } => {
                // Nothing stands out, and Enter does no harm.
                let title = "Do you trust this SSH server?";
                let compare = "Compare this fingerprint with the one from the server's \
                               administrator.";
                Dialog::new(title, ["Cancel", "Trust and Connect"], 0, window, cx).details([
                    message,
                    fingerprint,
                    compare.into(),
                ])
            }
            Question::ResultsFull { bytes } => {
                let title = "The open results take a lot of memory";
                let taken = format!("Together they take {} MB.", bytes / (1024 * 1024));
                let advice = "Close results that you no longer need, or let this one take more.";
                let mut lines = vec![taken, advice.to_owned()];
                if !pinned.is_empty() {
                    let bytes: u64 = pinned.iter().map(|(_, bytes)| bytes).sum();
                    let count = counted(pinned.len() as u64, "pinned result");
                    let verb = if pinned.len() == 1 { "takes" } else { "take" };
                    lines
                        .push(format!("{count} {verb} {} of it, and can be closed:", sized(bytes)));
                    let named = pinned.iter().take(3);
                    lines.extend(named.map(|(start, bytes)| format!("{}: {start}", sized(*bytes))));
                }
                Dialog::new(title, ["Stop the Query", "Use More Memory"], 1, window, cx)
                    .details(lines)
            }
            Question::Secret(kind) => {
                let title = match kind {
                    SecretKind::DatabasePassword => "Enter the database password",
                    SecretKind::SshPassword => "Enter the SSH password",
                    SecretKind::KeyPassphrase => "Enter the passphrase of the SSH key",
                };
                Dialog::new(title, ["Connect", "Cancel"], 1, window, cx).details(name).secret(
                    "Remember in the Keychain",
                    window,
                    cx,
                )
            }
        };
        let answered = move |reply: Reply, _: &mut Window, cx: &mut App| {
            let answer = match (&question, reply.button) {
                (Question::HostKey { .. }, 1) => Answer::TrustHost,
                (Question::ResultsFull { .. }, 1) => Answer::Continue,
                (Question::Secret(_), 0) => {
                    Answer::Secret { secret: Secret::from(reply.text), remember: reply.checked }
                }
                _ => Answer::Refuse,
            };
            Connections::answer(cx, job, answer);
        };
        let answered = std::rc::Rc::new(answered);
        self.ask_for(Some(job), Box::new(dialog), answered, window, cx);
    }

    fn warn_about_key(&mut self, why: String, window: &mut Window, cx: &mut Context<Self>) {
        let advice = "Somebody may be reading this connection, or the server was set up again. \
                      Raptor does not connect. Ask the server's administrator, and remove the \
                      old key from ~/.ssh/known_hosts only if they confirm the change.";
        let dialog = move |window: &mut Window, cx: &mut Context<Dialog>| {
            Dialog::new("The SSH server's key has changed", ["Close"], 0, window, cx)
                .details([why, advice.into()])
        };
        self.ask(dialog, std::rc::Rc::new(|_, _, _| {}), window, cx);
    }

    // Panels

    pub(super) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sheet = None;
        match self.before_sheet.take() {
            Some(focus) => focus.focus(window, cx),
            None => self.focus_editor(window, cx),
        }
        cx.notify();
    }

    fn open_form(
        &mut self,
        profile: Option<raptor_app::Profile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.sheet, Some(Sheet::Form(_))) {
            // It may hold something that the user has typed.
            return;
        }
        self.before_sheet = window.focused(cx);
        let connections = self.connections.clone();
        let form = cx.new(|cx| ConnectionForm::new(connections, profile, window, cx));
        cx.subscribe_in(&form, window, |this, _, event, window, cx| match event {
            FormEvent::Closed => this.close_sheet(window, cx),
            FormEvent::Saved(id) => {
                this.close_sheet(window, cx);
                this.saved(id, cx);
            }
            FormEvent::Delete(id) => this.ask_to_delete(id.clone(), window, cx),
        })
        .detach();
        self.sheet = Some(Sheet::Form(form));
        cx.notify();
    }

    fn saved(&mut self, id: &ProfileId, cx: &mut Context<Self>) {
        let state = self.connections.read(cx).state(id);
        match state.link {
            Link::Off | Link::Broken(_) => {
                // A new one is for the tab in front, unless that has its own.
                if self.front_profile(cx).is_none() {
                    self.choose(id.clone(), cx);
                } else if self.connections.read(cx).was_tried(id) {
                    Connections::connect(&self.connections, id, cx);
                } else {
                    self.tell("Saved. Choose the connection for a tab to use it.", cx);
                }
            }
            _ => self.tell("Saved. Changes count after you disconnect and connect again.", cx),
        }
    }

    fn ask_to_delete(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.connections.read(cx).get(&id) else { return };
        let title = format!("Delete the connection {}?", profile.name);
        let mut lines = vec!["Its saved passwords are deleted too. Your queries stay."];
        if !self.busy_tabs(Some(&id), cx).is_empty() {
            lines.push("What still runs is stopped, and open transactions are rolled back.");
        }
        let buttons = ["Cancel", "Delete"];
        let dialog = move |window: &mut Window, cx: &mut Context<Dialog>| {
            Dialog::new(title, buttons, 0, window, cx).details(lines)
        };
        let this = cx.weak_entity();
        let answered = move |reply: Reply, window: &mut Window, cx: &mut App| {
            if reply.button == 1 {
                let _ = this.update(cx, |this, cx| {
                    this.close_sheet(window, cx);
                    Connections::delete(&this.connections, &id, cx);
                });
            }
        };
        self.ask(dialog, std::rc::Rc::new(answered), window, cx);
    }

    // Actions

    /// Uses a connection for the tab in front.
    pub fn choose(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        let schema = self.connections.read(cx).get(&id).and_then(|p| p.default_schema.clone());
        self.tabs.update(cx, |tabs, cx| tabs.connect(Some(id.clone()), schema, cx));
        let link = self.connections.read(cx).state(&id).link;
        if matches!(link, Link::Off | Link::Broken(_)) {
            Connections::connect(&self.connections, &id, cx);
        }
    }

    pub(super) fn choose_connection(
        &mut self,
        _: &ChooseConnection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.front_profile(cx);
        let connections = self.connections.read(cx);
        if connections.all().is_empty() {
            return self.open_form(None, window, cx);
        }
        let this = cx.weak_entity();
        let mut items: Vec<_> = connections
            .all()
            .iter()
            .map(|profile| {
                let id = ProfileId(profile.id.clone());
                let detail = match connections.state(&id).link {
                    _ if current.as_ref() == Some(&id) => "in use".into(),
                    Link::On | Link::Loading => "connected".into(),
                    _ => profile.host.clone(),
                };
                let this = this.clone();
                Item::new(profile.name.clone(), detail, move |window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.choose_or_ask(id.clone(), window, cx);
                    });
                })
            })
            .collect();
        items.push(Item::new("New Connection", "", |window, cx| {
            window.dispatch_action(Box::new(NewConnection), cx);
        }));
        let hint = "Choose a connection for this tab";
        self.pick(hint, "No connection has this name.", items, window, cx);
    }

    pub(super) fn choose_schema(
        &mut self,
        _: &ChooseSchema,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.front_profile(cx) else {
            return self.tell("Choose a connection first.", cx);
        };
        let catalog = Backend::service(cx).catalog(&id).unwrap_or_default();
        let current = self.status.schema.clone();
        let items = catalog.schemas().map(|schema| {
            let name = schema.name().to_owned();
            let detail = if current.as_ref() == Some(&name) { "in use" } else { "" };
            let (this, id) = (cx.weak_entity(), id.clone());
            Item::new(name.clone(), detail, move |_, cx| {
                let command = Command::UseSchema { profile: id.clone(), schema: name.clone() };
                Backend::send(cx, command, |_, _| {});
                let _ = this.update(cx, |this, cx| {
                    this.tabs.update(cx, |tabs, cx| {
                        tabs.connect(Some(id.clone()), Some(name.clone()), cx);
                    });
                });
            })
        });
        let items = items.collect();
        self.pick("Choose a schema for this tab", "No schema has this name.", items, window, cx);
    }

    pub(super) fn go_to_table(
        &mut self,
        _: &GoToTable,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.front_profile(cx) else {
            return self.tell("Choose a connection first.", cx);
        };
        let catalog = Backend::service(cx).catalog(&id).unwrap_or_default();
        let this = cx.weak_entity();
        let found = relations(&catalog, self.status.schema.as_deref()).into_iter();
        let items = found.map(|(schema, object)| {
            let this = this.clone();
            Item::new(object.name.clone(), schema.clone(), move |window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.session.tree_hidden = false;
                    this.tree.update(cx, |tree, cx| {
                        tree.reveal(&schema, object.clone(), window, cx);
                    });
                    cx.notify();
                });
            })
        });
        self.pick("Go to a table or view", "No table has this name.", items.collect(), window, cx);
    }

    /// What the actions about connections do.
    pub(super) fn connection_actions(
        &self,
        root: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        root.on_action(cx.listener(Self::choose_connection))
            .on_action(cx.listener(Self::choose_schema))
            .on_action(cx.listener(Self::go_to_table))
            .on_action(cx.listener(|this, _: &NewConnection, window, cx| {
                this.open_form(None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &EditConnection, window, cx| {
                let id = this.front_profile(cx);
                match id.and_then(|id| this.connections.read(cx).get(&id).cloned()) {
                    Some(profile) => this.open_form(Some(profile), window, cx),
                    None => this.tell("This tab has no connection to edit.", cx),
                }
            }))
            .on_action(cx.listener(|this, _: &Connect, window, cx| match this.front_profile(cx) {
                Some(id) => Connections::connect(&this.connections, &id, cx),
                None => this.choose_connection(&ChooseConnection, window, cx),
            }))
            .on_action(cx.listener(|this, _: &StopConnecting, _, cx| {
                if let Some(id) = this.front_profile(cx) {
                    Connections::stop(&this.connections, &id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Disconnect, window, cx| {
                this.disconnect(window, cx);
            }))
            .on_action(cx.listener(|this, _: &RefreshSchema, _, cx| {
                let Some(id) = this.front_profile(cx) else {
                    return this.tell("Choose a connection first.", cx);
                };
                if let Link::On | Link::Loading = this.connections.read(cx).state(&id).link {
                    Connections::refresh(&this.connections, &id, cx);
                } else {
                    Connections::connect(&this.connections, &id, cx);
                }
            }))
    }
}
