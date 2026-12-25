//! The form for a connection.

use std::{collections::HashMap, path::PathBuf};

use gpui_kit::{
    base::FocusTrapElement as _,
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{
    Capabilities, Command, DbError, ErrorKind, EventKind, JobId, Profile, ProfileId, Secret,
    SecretKind, ServiceError, SshLogin, SshProfile, Stage, TlsChoice, usual_tls,
};

use super::Connections;
use crate::{
    backend::Backend,
    controls::{InputEvent, InputState, TextButton, field, floating, toggle},
    theme::{ActiveLook as _, Labels},
};

gpui_kit::actions!(
    raptor_form,
    [
        /// Closes the form without saving.
        Dismiss
    ]
);

const CONTEXT: &str = "ConnectionForm";
/// Hosts from the SSH config that are offered at once.
const OFFERED: usize = 6;

/// Binds its keys. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some("ConnectionForm > Input")),
    ]);
}

/// A place in the form, for problems.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum Field {
    Name,
    Host,
    Port,
    User,
    Password,
    Database,
    Schema,
    SshHost,
    SshPort,
    SshUser,
    KeyFile,
    SshSecret,
    Tls,
    CaFile,
    Uri,
}

const ALL: [Field; 15] = [
    Field::Name,
    Field::Host,
    Field::Port,
    Field::User,
    Field::Password,
    Field::Database,
    Field::Schema,
    Field::SshHost,
    Field::SshPort,
    Field::SshUser,
    Field::KeyFile,
    Field::SshSecret,
    Field::Tls,
    Field::CaFile,
    Field::Uri,
];

/// What the window has to do.
pub enum FormEvent {
    /// The form is done.
    Closed,
    /// The profile is saved.
    Saved(ProfileId),
    /// The user wants to delete this profile.
    Delete(ProfileId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Login {
    Agent,
    KeyFile,
    Password,
}

/// The form.
pub struct ConnectionForm {
    connections: Entity<Connections>,
    /// The profile as it was. Holds what the form does not show.
    base: Profile,
    is_new: bool,
    /// The kinds of database, by the name that profiles use.
    engines: Vec<(String, Capabilities)>,
    inputs: HashMap<Field, Entity<InputState>>,
    /// How long the texts were, to tell pasting from typing.
    lengths: HashMap<Field, usize>,
    ssh: bool,
    login: Login,
    tls: TlsChoice,
    /// The user has chosen how to encrypt, so the host decides it no more.
    tls_chosen: bool,
    color: Option<String>,
    read_only: bool,
    cache: bool,
    advanced: bool,
    hosts: Vec<String>,
    problems: HashMap<Field, SharedString>,
    /// What happened last, and whether it is good.
    message: Option<(bool, SharedString)>,
    /// About the URI that was pasted.
    notes: Vec<SharedString>,
    testing: Option<JobId>,
    saving: bool,
    focus: FocusHandle,
}

impl EventEmitter<FormEvent> for ConnectionForm {}

impl ConnectionForm {
    /// The form for a profile, or for a new one.
    pub fn new(
        connections: Entity<Connections>,
        profile: Option<Profile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let is_new = profile.is_none();
        let engines = Backend::service(cx).engines();
        let (engine, port) = engines
            .first()
            .map(|(name, can)| (name.as_str(), can.default_port))
            .unwrap_or_default();
        let base = profile.unwrap_or_else(|| Profile::new("", engine, "", port));
        let saved = if is_new { "" } else { "Empty keeps the saved one" };
        let ssh = base.ssh.clone();
        let text = |field: Field| match field {
            Field::Name => base.name.clone(),
            Field::Host => base.host.clone(),
            Field::Port => base.port.to_string(),
            Field::User => base.user.clone(),
            Field::Database => base.database.clone().unwrap_or_default(),
            Field::Schema => base.default_schema.clone().unwrap_or_default(),
            Field::SshHost => ssh.as_ref().map(|s| s.host.clone()).unwrap_or_default(),
            Field::SshPort => ssh.as_ref().map_or(22, |s| s.port).to_string(),
            Field::SshUser => ssh.as_ref().map(|s| s.user.clone()).unwrap_or_default(),
            Field::KeyFile => match ssh.as_ref().map(|s| &s.login) {
                Some(SshLogin::KeyFile(path)) => path.to_string_lossy().into_owned(),
                _ => String::new(),
            },
            Field::CaFile => {
                let file = base.tls.ca_file.as_ref();
                file.map(|path| path.to_string_lossy().into_owned()).unwrap_or_default()
            }
            Field::Password | Field::SshSecret | Field::Tls | Field::Uri => String::new(),
        };
        let mut inputs = HashMap::new();
        for field in ALL {
            let hint = match field {
                Field::Name => "The host, if empty",
                Field::Host => "db.example.com",
                Field::Password | Field::SshSecret => saved,
                Field::Database => "Named like the user, if empty",
                Field::Schema => "Optional",
                Field::SshHost => "bastion.example.com, or a name from your SSH config",
                Field::KeyFile => "~/.ssh/id_ed25519",
                Field::CaFile => "Optional",
                Field::Uri => "Paste a connection URI to fill in the form",
                _ => "",
            };
            let masked = matches!(field, Field::Password | Field::SshSecret);
            let input = cx.new(|cx| {
                let state = InputState::new(window, cx).placeholder(hint).masked(masked);
                state.default_value(text(field))
            });
            cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => this.typed(field, input, window, cx),
                    InputEvent::PressEnter { .. } if field == Field::Uri => {
                        this.take_uri(field, window, cx);
                    }
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    _ => {}
                }
            })
            .detach();
            inputs.insert(field, input);
        }
        let login = match ssh.as_ref().map(|s| &s.login) {
            Some(SshLogin::KeyFile(_)) => Login::KeyFile,
            Some(SshLogin::Password) => Login::Password,
            _ => Login::Agent,
        };
        let this = Self {
            connections,
            lengths: HashMap::new(),
            ssh: ssh.is_some(),
            login,
            tls: if is_new { usual_tls("localhost") } else { base.tls.mode },
            tls_chosen: !is_new,
            color: base.color.clone(),
            read_only: base.read_only,
            cache: base.cache_schema,
            advanced: false,
            hosts: Vec::new(),
            problems: HashMap::new(),
            message: None,
            notes: Vec::new(),
            testing: None,
            saving: false,
            focus: cx.focus_handle(),
            base,
            is_new,
            engines,
            inputs,
        };
        this.inputs[&Field::Name].update(cx, |input, cx| input.focus(window, cx));
        let weak = cx.weak_entity();
        Backend::send(cx, Command::ListSshHosts, move |event, cx| {
            if let EventKind::SshHosts(hosts) = event {
                let _ = weak.update(cx, |this, cx| {
                    this.hosts = hosts;
                    cx.notify();
                });
            }
        });
        this
    }

    // For tests, and for the pictures

    /// What a field holds.
    pub fn text(&self, field: Field, cx: &App) -> String {
        self.inputs[&field].read(cx).value().to_string()
    }

    /// Fills in a field.
    pub fn set(
        &mut self,
        field: Field,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.into();
        self.lengths.insert(field, text.len());
        self.inputs[&field].update(cx, |input, cx| input.set_value(text, window, cx));
        self.changed(field, cx);
    }

    /// What is wrong with a field.
    pub fn problem(&self, field: Field) -> Option<&str> {
        self.problems.get(&field).map(|text| &**text)
    }

    /// What happened last.
    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(_, text)| &**text)
    }

    /// What is worth knowing about the URI that was pasted.
    pub fn notes(&self) -> &[SharedString] {
        &self.notes
    }

    /// Hosts of the SSH config.
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    /// Asks the window to delete the profile.
    pub fn delete(&self, cx: &mut Context<Self>) {
        cx.emit(FormEvent::Delete(ProfileId(self.base.id.clone())));
    }

    /// The kind of database, by the name that profiles use.
    pub fn engine(&self) -> &str {
        &self.base.engine
    }

    /// Chooses the kind of database. A port that is only the usual one changes too.
    pub fn choose_engine(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let port = |name: &str| self.can(name).map(|can| can.default_port.to_string());
        let (old, new) = (port(&self.base.engine), port(name));
        self.base.engine = name.into();
        if let Some(new) = new
            && old.is_some_and(|old| old == self.text(Field::Port, cx).trim())
        {
            self.set(Field::Port, new, window, cx);
        }
        self.message = None;
        cx.notify();
    }

    fn can(&self, engine: &str) -> Option<&Capabilities> {
        self.engines.iter().find(|(name, _)| name == engine).map(|(_, can)| can)
    }

    /// Whether the user has to say which database on the server.
    fn has_databases(&self) -> bool {
        self.can(&self.base.engine).is_some_and(|can| can.databases)
    }

    /// The chosen mode of encryption.
    pub fn tls(&self) -> TlsChoice {
        self.tls
    }

    /// Shows the part for SSH, or hides it.
    pub fn use_ssh(&mut self, on: bool, cx: &mut Context<Self>) {
        self.ssh = on;
        cx.notify();
    }

    /// Shows the part that few people need.
    pub fn show_advanced(&mut self, on: bool, cx: &mut Context<Self>) {
        self.advanced = on;
        cx.notify();
    }

    // Typing

    fn typed(
        &mut self,
        field: Field,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = input.read(cx).value();
        // A URI may hold a password, so a pasted one does not stay in view.
        // Whoever types one by hand presses Enter at the end.
        let before = self.lengths.insert(field, text.len()).unwrap_or_default();
        let pasted = text.contains("://") && text.len() > before + 4;
        if pasted && matches!(field, Field::Uri | Field::Host) {
            self.take_uri(field, window, cx);
        } else {
            self.changed(field, cx);
        }
    }

    fn changed(&mut self, field: Field, cx: &mut Context<Self>) {
        self.problems.remove(&field);
        self.message = None;
        if field == Field::Host && !self.tls_chosen {
            self.tls = usual_tls(self.text(Field::Host, cx).trim());
        }
        cx.notify();
    }

    /// Fills in the form from a URI, and removes it from view at once.
    fn take_uri(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let uri = self.text(field, cx).trim().to_owned();
        if uri.is_empty() {
            return;
        }
        let old = if field == Field::Host { self.base.host.clone() } else { String::new() };
        self.set(field, old, window, cx);
        self.notes.clear();
        let mut profile = self.read(cx).0;
        if self.is_new {
            // The URI decides, not what was filled in for a new connection.
            (profile.database, profile.default_schema) = (None, None);
        }
        let harmless = !uri.contains('@') && !uri.to_ascii_lowercase().contains("password");
        let this = cx.weak_entity();
        let command = Command::ReadUri { profile: Box::new(profile), uri: Secret::from(&*uri) };
        Backend::send_in(window, cx, command, move |event, window, cx| {
            let _ = this.update(cx, |this, cx| match event {
                EventKind::UriRead { profile, password, ignored, notices } => {
                    this.fill_in(&profile, password, window, cx);
                    this.notes = notices.into_iter().map(Into::into).collect();
                    if !ignored.is_empty() {
                        let list = ignored.join(", ");
                        this.notes
                            .push(format!("These parameters have no effect here: {list}.").into());
                    }
                    this.show_uri(*profile, window, cx);
                }
                EventKind::Failed(error) => {
                    if harmless {
                        this.set(field, uri.clone(), window, cx);
                    }
                    this.problems.insert(field, error.to_string().into());
                    cx.notify();
                }
                _ => {}
            });
        });
    }

    fn fill_in(
        &mut self,
        profile: &Profile,
        password: Option<Secret>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.base.engine.clone_from(&profile.engine);
        if self.text(Field::Name, cx).trim().is_empty() {
            self.set(Field::Name, profile.name.clone(), window, cx);
        }
        self.set(Field::Host, profile.host.clone(), window, cx);
        self.set(Field::Port, profile.port.to_string(), window, cx);
        self.set(Field::User, profile.user.clone(), window, cx);
        let database = profile.database.clone().unwrap_or_default();
        self.set(Field::Database, database, window, cx);
        let schema = profile.default_schema.clone().unwrap_or_default();
        self.set(Field::Schema, schema, window, cx);
        if let Some(password) = password {
            self.set(Field::Password, password.expose().to_owned(), window, cx);
        }
        (self.tls, self.tls_chosen) = (profile.tls.mode, true);
        // Settings that the form does not show.
        self.base.timeout_ms = profile.timeout_ms;
        self.base.time_zone.clone_from(&profile.time_zone);
    }

    /// Shows the URI without its password.
    fn show_uri(&self, profile: Profile, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let command = Command::WriteUri { profile: Box::new(profile) };
        Backend::send_in(window, cx, command, move |event, window, cx| {
            if let EventKind::UriWritten(uri) = event {
                let _ = this.update(cx, |this, cx| this.set(Field::Uri, uri, window, cx));
            }
        });
    }

    fn copy_uri(&mut self, cx: &mut Context<Self>) {
        let command = Command::WriteUri { profile: Box::new(self.read(cx).0) };
        let this = cx.weak_entity();
        Backend::send(cx, command, move |event, cx| {
            if let EventKind::UriWritten(uri) = event {
                cx.write_to_clipboard(ClipboardItem::new_string(uri));
                let _ = this.update(cx, |this, cx| {
                    this.message = Some((true, "Copied, without the password.".into()));
                    cx.notify();
                });
            }
        });
    }

    fn choose_file(&self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let options =
            PathPromptOptions { files: true, directories: false, multiple: false, prompt: None };
        let answer = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let files = answer.await.ok().and_then(Result::ok).flatten().unwrap_or_default();
            let Some(file) = files.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                this.set(field, file.to_string_lossy().into_owned(), window, cx);
            });
        })
        .detach();
    }

    // Reading the form

    /// The profile as the form has it, and what is wrong with it.
    fn read(&self, cx: &App) -> (Profile, HashMap<Field, SharedString>) {
        let mut problems = HashMap::new();
        let text = |field| self.text(field, cx).trim().to_owned();
        let some = |field| Some(text(field)).filter(|text| !text.is_empty());
        let mut port = |field, usual| {
            text(field).parse::<u16>().ok().filter(|port| *port > 0).unwrap_or_else(|| {
                problems.insert(field, "A number from 1 to 65535.".into());
                usual
            })
        };
        let mut profile = self.base.clone();
        profile.port = port(Field::Port, profile.port);
        let ssh_port = if self.ssh { port(Field::SshPort, 22) } else { 22 };
        profile.host = text(Field::Host);
        profile.name = some(Field::Name).unwrap_or_else(|| profile.host.clone());
        profile.user = text(Field::User);
        profile.database = some(Field::Database).filter(|_| self.has_databases());
        profile.default_schema = some(Field::Schema);
        profile.color.clone_from(&self.color);
        (profile.read_only, profile.cache_schema) = (self.read_only, self.cache);
        profile.tls.mode = self.tls;
        profile.tls.ca_file = some(Field::CaFile).map(|path| from_home(&path));
        if profile.host.is_empty() {
            problems.insert(Field::Host, "The server's name or address is missing.".into());
        }
        profile.ssh = self.ssh.then(|| {
            let old = self.base.ssh.clone();
            let host = text(Field::SshHost);
            if host.is_empty() {
                problems.insert(Field::SshHost, "The SSH server's name is missing.".into());
            }
            let login = match self.login {
                Login::Agent => SshLogin::Agent,
                Login::Password => SshLogin::Password,
                Login::KeyFile => {
                    let path = some(Field::KeyFile);
                    if path.is_none() {
                        problems.insert(Field::KeyFile, "Which key file?".into());
                    }
                    SshLogin::KeyFile(from_home(&path.unwrap_or_default()))
                }
            };
            SshProfile {
                host,
                port: ssh_port,
                user: text(Field::SshUser),
                login,
                jump: old.as_ref().and_then(|old| old.jump.clone()),
                unknown: old.map(|old| old.unknown).unwrap_or_default(),
            }
        });
        (profile, problems)
    }

    fn secrets(&self, cx: &App) -> Vec<(SecretKind, Secret)> {
        let ssh = match self.login {
            _ if !self.ssh => None,
            Login::Password => Some(SecretKind::SshPassword),
            Login::KeyFile | Login::Agent => Some(SecretKind::KeyPassphrase),
        };
        let fields =
            [(Some(SecretKind::DatabasePassword), Field::Password), (ssh, Field::SshSecret)];
        let secrets = fields.into_iter().filter_map(|(kind, field)| {
            let text = self.text(field, cx);
            Some((kind?, Secret::from(text))).filter(|(_, secret)| !secret.expose().is_empty())
        });
        secrets.collect()
    }

    /// The profile, if it can be used. Otherwise marks what is wrong.
    fn checked(&mut self, cx: &mut Context<Self>) -> Option<Profile> {
        let (profile, problems) = self.read(cx);
        self.message = None;
        self.problems = problems;
        cx.notify();
        self.problems.is_empty().then_some(profile)
    }

    // Test and Save

    /// Logs in once.
    pub fn test(&mut self, cx: &mut Context<Self>) {
        if self.testing.is_some() {
            return;
        }
        let Some(profile) = self.checked(cx) else { return };
        let command =
            Command::TestConnection { profile: Box::new(profile), secrets: self.secrets(cx) };
        let this = cx.weak_entity();
        let job = Connections::send(&self.connections.clone(), cx, command, move |event, cx| {
            let _ = this.update(cx, |this, cx| {
                match event {
                    EventKind::Tested { server_version, encrypted } => {
                        let how = if *encrypted { "encrypted" } else { "not encrypted" };
                        let text = format!("It works. Server version {server_version}, {how}.");
                        this.message = Some((true, text.into()));
                    }
                    EventKind::Finished { .. } => this.testing = None,
                    EventKind::Failed(error) => {
                        this.testing = None;
                        this.failed(error);
                    }
                    _ => {}
                }
                cx.notify();
            });
        });
        self.testing = Some(job);
    }

    fn failed(&mut self, error: &ServiceError) {
        let field = match error {
            ServiceError::Cancelled => return,
            ServiceError::Database(error) => at_fault(error, self.login),
            _ => None,
        };
        match field {
            Some(field) => {
                self.advanced |= matches!(field, Field::Tls | Field::CaFile);
                self.problems.insert(field, error.to_string().into());
            }
            None => self.message = Some((false, error.to_string().into())),
        }
    }

    /// Saves the profile, and its passwords in the Keychain.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(profile) = self.checked(cx) else { return };
        self.stop_test(cx);
        self.saving = true;
        let id = ProfileId(profile.id.clone());
        let command =
            Command::SaveProfile { profile: Box::new(profile), secrets: self.secrets(cx) };
        let (this, window) = (cx.weak_entity(), window.window_handle());
        Connections::send(&self.connections.clone(), cx, command, move |event, cx| {
            let _ = window.update(cx, |_, _, cx| {
                let _ = this.update(cx, |this, cx| match event {
                    EventKind::Finished { .. } => cx.emit(FormEvent::Saved(id.clone())),
                    EventKind::Failed(error) => {
                        this.saving = false;
                        this.failed(error);
                        cx.notify();
                    }
                    _ => {}
                });
            });
        });
    }

    fn stop_test(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = self.testing.take() {
            Backend::send(cx, Command::Cancel { job }, |_, _| {});
            cx.notify();
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.stop_test(cx);
        cx.emit(FormEvent::Closed);
    }

    // Drawing

    fn row(&self, label: &'static str, field_name: Field, cx: &App) -> Div {
        let input = field(&self.inputs[&field_name], cx).aria_label(label);
        self.labelled(label, div().flex_1().min_w_0().child(input), Some(field_name), cx)
    }

    fn labelled(
        &self,
        label: &'static str,
        content: impl IntoElement,
        field: Option<Field>,
        cx: &App,
    ) -> Div {
        let colors = *cx.colors();
        let problem = field.and_then(|field| self.problems.get(&field)).cloned();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(112.)).flex_shrink_0().text_color(colors.muted).child(label))
                    .child(content),
            )
            .when_some(problem, |row, problem| {
                row.child(div().pl(px(124.)).text_color(colors.error).child(problem))
            })
    }

    fn file_row(&self, label: &'static str, name: Field, cx: &mut Context<Self>) -> Div {
        let this = cx.weak_entity();
        let input = field(&self.inputs[&name], cx).aria_label(label);
        let button = TextButton::new(label, "Choose…").on_click(move |window, cx| {
            let _ = this.update(cx, |this, cx| this.choose_file(name, window, cx));
        });
        let content = div()
            .flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(div().flex_1().min_w_0().child(input))
            .child(button);
        self.labelled(label, content, Some(name), cx)
    }

    /// A row of buttons of which one is chosen.
    fn choices<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        options: &[(&'static str, T)],
        chosen: T,
        choose: impl Fn(&mut Self, T) + Copy + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let buttons = options.iter().enumerate().map(|(ix, (label, value))| {
            let (this, value) = (cx.weak_entity(), *value);
            TextButton::new((id, ix), *label).chosen(value == chosen).on_click(move |_, cx| {
                let _ = this.update(cx, |this, cx| {
                    choose(this, value);
                    this.message = None;
                    cx.notify();
                });
            })
        });
        div().flex().flex_wrap().gap_2().children(buttons)
    }

    fn switch(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        change: impl Fn(&mut Self, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> crate::controls::Toggle {
        let this = cx.weak_entity();
        toggle(id, label, on, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| {
                change(this, on);
                cx.notify();
            });
        })
    }

    /// The kinds of database, if there is a choice.
    fn engine_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.engines.len() < 2 {
            return None;
        }
        let buttons = self.engines.iter().map(|(name, can)| {
            let (this, engine) = (cx.weak_entity(), name.clone());
            let id = SharedString::from(format!("engine-{name}"));
            TextButton::new(id, can.display_name.clone())
                .chosen(*name == self.base.engine)
                .on_click(move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.choose_engine(&engine, window, cx));
                })
        });
        let buttons = div().flex().flex_wrap().gap_2().children(buttons);
        Some(self.labelled("Type", buttons, None, cx))
    }

    fn ssh_part(&self, cx: &mut Context<Self>) -> Div {
        let typed = self.text(Field::SshHost, cx).to_lowercase();
        let offered = self.hosts.iter().filter(|host| {
            let host = host.to_lowercase();
            host.contains(&typed) && host != typed
        });
        let offered: Vec<_> = offered
            .take(OFFERED)
            .map(|host| {
                let (this, host) = (cx.weak_entity(), host.clone());
                let id = SharedString::from(format!("ssh-host-{host}"));
                TextButton::new(id, host.clone()).on_click(move |window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.set(Field::SshHost, host.clone(), window, cx);
                    });
                })
            })
            .collect();
        let logins = [
            ("SSH agent", Login::Agent),
            ("Key file", Login::KeyFile),
            ("Password", Login::Password),
        ];
        let login = self.choices(
            "login",
            &logins,
            self.login,
            |this, login| {
                this.login = login;
                this.problems.remove(&Field::SshSecret);
            },
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.row("SSH host", Field::SshHost, cx))
            .when(!offered.is_empty(), |part| {
                part.child(self.labelled(
                    "",
                    div().flex().flex_wrap().gap_2().children(offered),
                    None,
                    cx,
                ))
            })
            .child(self.row("SSH port", Field::SshPort, cx))
            .child(self.row("SSH user", Field::SshUser, cx))
            .child(self.labelled("Log in with", login, None, cx))
            .when(self.login == Login::KeyFile, |part| {
                part.child(self.file_row("Key file", Field::KeyFile, cx))
            })
            .when(self.login == Login::KeyFile, |part| {
                part.child(self.row("Passphrase", Field::SshSecret, cx))
            })
            .when(self.login == Login::Password, |part| {
                part.child(self.row("SSH password", Field::SshSecret, cx))
            })
            .when(
                self.login == Login::Agent && self.problems.contains_key(&Field::SshSecret),
                |part| {
                    let text = self.problems[&Field::SshSecret].clone();
                    part.child(div().pl(px(124.)).text_color(cx.colors().error).child(text))
                },
            )
    }

    fn advanced_part(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.colors().muted;
        let modes = [
            ("Encrypted and verified", TlsChoice::Verify),
            ("Encrypted only", TlsChoice::RequireUnverified),
            ("Off", TlsChoice::Off),
        ];
        let tls = self.choices(
            "tls",
            &modes,
            self.tls,
            |this, tls| {
                (this.tls, this.tls_chosen) = (tls, true);
                this.problems.remove(&Field::Tls);
            },
            cx,
        );
        let mut colors = vec![("None", None)];
        colors.extend(Labels::NAMES.iter().map(|name| (*name, Some(*name))));
        let chosen = self.color.as_deref();
        let chosen = Labels::NAMES.iter().find(|name| chosen == Some(**name)).copied();
        let label = self.choices(
            "color",
            &colors,
            chosen,
            |this, color| {
                this.color = color.map(Into::into);
            },
            cx,
        );
        let this = cx.weak_entity();
        let copy = TextButton::new("copy-uri", "Copy").on_click(move |_, cx| {
            let _ = this.update(cx, |this, cx| this.copy_uri(cx));
        });
        let uri = div()
            .flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(field(&self.inputs[&Field::Uri], cx).aria_label("JDBC URI")),
            )
            .child(copy);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.labelled("JDBC URI", uri, Some(Field::Uri), cx))
            .child(self.labelled("Encryption", tls, Some(Field::Tls), cx))
            .child(self.file_row("CA file", Field::CaFile, cx))
            .child(self.labelled("Color label", label, None, cx))
            .child(self.switch(
                "read-only",
                "Read-only",
                self.read_only,
                |this, on| this.read_only = on,
                cx,
            ))
            .when(self.read_only, |part| {
                part.child(div().text_color(muted).child(
                    "This prevents accidents. Only a database user without write rights is \
                     real protection.",
                ))
            })
            .child(self.switch(
                "cache",
                "Keep table and column names on this Mac",
                self.cache,
                |this, on| this.cache = on,
                cx,
            ))
    }
}

/// The place that an error is about.
fn at_fault(error: &DbError, login: Login) -> Option<Field> {
    Some(match (&error.kind, error.stage) {
        (ErrorKind::TlsRefused, _) => Field::Tls,
        (_, Stage::SshReach) => Field::SshHost,
        (_, Stage::SshLogin) if login == Login::KeyFile => Field::KeyFile,
        (_, Stage::SshLogin) => Field::SshSecret,
        (_, Stage::DatabaseReach) => Field::Host,
        (_, Stage::DatabaseLogin) => Field::Password,
        (_, Stage::Statement) => return None,
    })
}

/// A path as people type it.
fn from_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => path.into(),
    }
}

impl Render for ConnectionForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *cx.colors();
        let weak = cx.weak_entity();
        let act = |change: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let this = weak.clone();
            move |window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| change(this, window, cx));
            }
        };
        let testing = self.testing.is_some();
        let test = TextButton::new("test", if testing { "Stop" } else { "Test Connection" })
            .on_click(act(
                |this, _, cx| {
                    if this.testing.is_some() { this.stop_test(cx) } else { this.test(cx) }
                },
            ));
        let more = if self.advanced { "Hide Advanced" } else { "Advanced…" };
        let buttons = div()
            .flex()
            .gap_2()
            .when(!self.is_new, |buttons| {
                buttons.child(TextButton::new("delete", "Delete…").on_click(act(|this, _, cx| {
                    this.delete(cx);
                })))
            })
            .child(div().flex_1())
            .child(TextButton::new("cancel", "Cancel").on_click(act(|this, _, cx| this.close(cx))))
            .child(test)
            .child(
                TextButton::new("save", "Save")
                    .main()
                    .on_click(act(|this, window, cx| this.save(window, cx))),
            );
        let title = if self.is_new { "New Connection" } else { "Edit Connection" };
        floating(cx)
            .id("connection-form")
            .key_context(CONTEXT)
            .role(Role::Dialog)
            .aria_label(title)
            .w(px(600.))
            .max_h(window.viewport_size().height - px(80.))
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.close(cx)))
            .child(
                div()
                    .id("fields")
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .overflow_y_scroll()
                    .children(self.engine_row(cx))
                    .child(self.row("Name", Field::Name, cx))
                    .child(self.row("Host", Field::Host, cx))
                    .child(self.row("Port", Field::Port, cx))
                    .child(self.row("User", Field::User, cx))
                    .child(self.row("Password", Field::Password, cx))
                    .when(self.has_databases(), |form| {
                        form.child(self.row("Database", Field::Database, cx))
                    })
                    .child(self.row("Default schema", Field::Schema, cx))
                    .child(self.switch(
                        "ssh",
                        "Connect through an SSH server",
                        self.ssh,
                        |this, on| this.ssh = on,
                        cx,
                    ))
                    .when(self.ssh, |form| form.child(self.ssh_part(cx)))
                    .child(div().flex().child(TextButton::new("advanced", more).on_click(act(
                        |this, _, cx| {
                            this.advanced = !this.advanced;
                            cx.notify();
                        },
                    ))))
                    .when(self.advanced, |form| form.child(self.advanced_part(cx)))
                    .children(
                        self.notes
                            .iter()
                            .map(|note| div().text_color(colors.muted).child(note.clone())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .border_t_1()
                    .border_color(colors.line)
                    .when_some(self.message.clone(), |part, (good, text)| {
                        let color = if good { colors.success } else { colors.error };
                        part.child(
                            div()
                                .id("outcome")
                                .role(Role::Status)
                                .aria_label(text.clone())
                                .text_color(color)
                                .child(text),
                        )
                    })
                    .when(testing, |part| {
                        part.child(div().text_color(colors.muted).child("Connecting…"))
                    })
                    .child(buttons),
            )
            .focus_trap("connection-form", &self.focus)
    }
}

#[cfg(test)]
mod tests {
    use raptor_app::{DbError, ErrorKind, Stage};

    use super::{Field, Login, at_fault, from_home};

    #[test]
    fn errors_are_shown_where_they_can_be_fixed() {
        for (stage, field) in [
            (Stage::SshReach, Some(Field::SshHost)),
            (Stage::SshLogin, Some(Field::KeyFile)),
            (Stage::DatabaseReach, Some(Field::Host)),
            (Stage::DatabaseLogin, Some(Field::Password)),
            (Stage::Statement, None),
        ] {
            assert_eq!(at_fault(&DbError::new(stage, ""), Login::KeyFile), field);
        }
        let tls = DbError::new(Stage::DatabaseReach, "").with_kind(ErrorKind::TlsRefused);
        assert_eq!(at_fault(&tls, Login::Agent), Some(Field::Tls));
    }

    #[test]
    fn a_tilde_means_the_home_folder() {
        let home = std::env::home_dir().unwrap();
        assert_eq!(from_home("~/.ssh/id"), home.join(".ssh/id"));
        assert_eq!(from_home("/a/~/b"), std::path::Path::new("/a/~/b"));
    }
}
