//! The saved connections, and how each of them is doing.

mod form;

use std::{
    collections::{HashMap, HashSet},
    time::SystemTime,
};

use gpui_kit::{App, Context, Entity, EventEmitter};
use raptor_app::{
    Answer, Command, ErrorKind, Event, EventKind, IntrospectScope, IntrospectStep, JobId, Profile,
    ProfileId, Question, ServiceError,
};

use crate::{backend::Backend, status::Link};

pub use form::{ConnectionForm, Field, FormEvent, init};

/// What to say when the Keychain cannot be used.
pub(crate) const NOT_SAVED: &str =
    "The Keychain cannot be used. Passwords are kept until Raptor quits.";

/// What the window has to know.
pub enum ConnectionsEvent {
    /// The list or a connection is different now.
    Changed,
    /// A job waits for an answer.
    Asked(JobId, Question),
    /// The job has ended, so its question is void.
    Ended(JobId),
    /// Tell the user.
    Tell(String),
    /// An SSH server has another key than before. There is no way past it.
    KeyChanged(String),
}

/// How a connection is doing.
#[derive(Clone, Default)]
pub struct State {
    /// The connection.
    pub link: Link,
    /// The job that connects or loads.
    pub job: Option<JobId>,
    /// When the schema was read.
    pub refreshed: Option<SystemTime>,
    /// Reading it again has failed.
    pub stale: bool,
}

/// Every saved connection.
pub struct Connections {
    profiles: Vec<Profile>,
    /// The list has been read.
    read: bool,
    states: HashMap<ProfileId, State>,
    /// Profiles that were connected or tried since the start.
    tried: HashSet<ProfileId>,
}

impl EventEmitter<ConnectionsEvent> for Connections {}

impl Connections {
    /// Reads the list.
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.subscribe(&Backend::of(cx), |this, _, event: &Event, cx| this.heard(event, cx)).detach();
        Backend::send(cx, Command::ListProfiles, |_, _| {});
        Self { profiles: Vec::new(), read: false, states: HashMap::new(), tried: HashSet::new() }
    }

    fn heard(&mut self, event: &Event, cx: &mut Context<Self>) {
        match &event.kind {
            EventKind::Profiles(profiles) => {
                self.profiles.clone_from(profiles);
                self.read = true;
            }
            EventKind::Connected { profile, .. } => {
                let state = self.states.entry(profile.clone()).or_default();
                state.link = if state.job.is_some() { Link::Loading } else { Link::On };
            }
            EventKind::Disconnected { profile } => {
                self.states.entry(profile.clone()).or_default().link = Link::Off;
            }
            EventKind::CatalogChanged { profile, stale, refreshed, .. } => {
                let state = self.states.entry(profile.clone()).or_default();
                (state.stale, state.refreshed) = (*stale, *refreshed);
            }
            _ => return,
        }
        cx.emit(ConnectionsEvent::Changed);
        cx.notify();
    }

    /// The saved profiles.
    pub fn all(&self) -> &[Profile] {
        &self.profiles
    }

    /// Whether the list is known.
    pub fn is_read(&self) -> bool {
        self.read
    }

    /// One profile.
    pub fn get(&self, id: &ProfileId) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.id == id.0)
    }

    /// How a connection is doing.
    pub fn state(&self, id: &ProfileId) -> State {
        self.states.get(id).cloned().unwrap_or_default()
    }

    /// Whether it was connected or tried since the start.
    pub fn was_tried(&self, id: &ProfileId) -> bool {
        self.tried.contains(id)
    }

    /// Starts a job that may ask the user something.
    pub fn send(
        this: &Entity<Self>,
        cx: &mut App,
        command: Command,
        mut heard: impl FnMut(&EventKind, &mut App) + 'static,
    ) -> JobId {
        let this = this.downgrade();
        // Known only once the job has started, which is before its first event.
        let own = std::rc::Rc::new(std::cell::Cell::new(None));
        let slot = own.clone();
        let job = Backend::send(cx, command, move |event, cx| {
            let Some(job) = own.get() else { return };
            let news = match &event {
                EventKind::Asked(question) => Some(ConnectionsEvent::Asked(job, question.clone())),
                EventKind::SecretsNotSaved => Some(ConnectionsEvent::Tell(NOT_SAVED.into())),
                EventKind::Finished { .. } | EventKind::Failed(_) => {
                    Some(ConnectionsEvent::Ended(job))
                }
                _ => None,
            };
            if let Some(news) = news {
                let _ = this.update(cx, |_, cx| cx.emit(news));
            }
            if let EventKind::Failed(ServiceError::Database(error)) = &event
                && error.kind == ErrorKind::HostKeyChanged
            {
                let news = ConnectionsEvent::KeyChanged(error.message.clone());
                let _ = this.update(cx, |_, cx| cx.emit(news));
            }
            heard(&event, cx);
        });
        slot.set(Some(job));
        job
    }

    /// Answers a question.
    pub fn answer(cx: &mut App, job: JobId, answer: Answer) {
        Backend::send(cx, Command::Answer { job, answer }, |_, _| {});
    }

    /// Connects, and loads the schema.
    pub fn connect(this: &Entity<Self>, id: &ProfileId, cx: &mut App) {
        if this.read(cx).state(id).job.is_some() {
            return;
        }
        let (weak, key) = (this.downgrade(), id.clone());
        let command = Command::Connect { profile: id.clone() };
        let job = Self::send(this, cx, command, move |event, cx| {
            let link = match event {
                EventKind::Finished { .. } => Link::On,
                EventKind::Failed(ServiceError::Cancelled) => Link::Off,
                EventKind::Failed(error) => Link::Broken(error.to_string().into()),
                _ => return,
            };
            let _ = weak.update(cx, |this, cx| {
                let state = this.states.entry(key.clone()).or_default();
                state.job = None;
                // Loading can be stopped without closing the connection.
                let loading = state.link == Link::Loading;
                state.link = if link == Link::Off && loading { Link::On } else { link };
                cx.emit(ConnectionsEvent::Changed);
                cx.notify();
            });
        });
        this.update(cx, |this, cx| {
            this.tried.insert(id.clone());
            let state = this.states.entry(id.clone()).or_default();
            state.job = Some(job);
            if state.link != Link::On {
                state.link = Link::Connecting;
            }
            cx.emit(ConnectionsEvent::Changed);
            cx.notify();
        });
    }

    /// Stops connecting or loading.
    pub fn stop(this: &Entity<Self>, id: &ProfileId, cx: &mut App) {
        if let Some(job) = this.read(cx).state(id).job {
            Backend::send(cx, Command::Cancel { job }, |_, _| {});
        }
    }

    /// The profile that a job connects.
    pub fn of_job(&self, job: JobId) -> Option<&Profile> {
        let (id, _) = self.states.iter().find(|(_, state)| state.job == Some(job))?;
        self.get(id)
    }

    /// Reads every schema again.
    pub fn refresh(this: &Entity<Self>, id: &ProfileId, cx: &mut App) {
        let (step, scope) = (IntrospectStep::Structure, IntrospectScope::AllSchemas);
        let weak = this.downgrade();
        let command = Command::Refresh { profile: id.clone(), step, scope };
        Self::send(this, cx, command, move |event, cx| {
            if let EventKind::Failed(error) = event {
                let news = ConnectionsEvent::Tell(error.to_string());
                let _ = weak.update(cx, |_, cx| cx.emit(news));
            }
        });
    }

    /// Closes every session of a profile.
    pub fn disconnect(id: &ProfileId, cx: &mut App) {
        Backend::send(cx, Command::Disconnect { profile: id.clone() }, |_, _| {});
    }

    /// The profiles with a connection, or on the way to one.
    pub fn open(&self) -> Vec<ProfileId> {
        let open = |state: &State| !matches!(state.link, Link::Off | Link::Broken(_));
        self.states.iter().filter(|(_, state)| open(state)).map(|(id, _)| id.clone()).collect()
    }

    /// Deletes a profile with its passwords.
    pub fn delete(this: &Entity<Self>, id: &ProfileId, cx: &mut App) {
        let weak = this.downgrade();
        Self::send(this, cx, Command::DeleteProfile { profile: id.clone() }, move |event, cx| {
            if let EventKind::Failed(error) = event {
                let news = ConnectionsEvent::Tell(error.to_string());
                let _ = weak.update(cx, |_, cx| cx.emit(news));
            }
        });
    }
}
