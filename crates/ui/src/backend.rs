//! The bridge to the service: sends commands and hands out events (CNC-5).

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui_kit::{
    App, AppContext as _, AsyncApp, Context, Entity, EventEmitter, Global, Task, Window,
};
use raptor_app::{
    Actor, Command, Event, EventKind, FileCommand, JobId, Limits, LocalService, Request, Service,
};

/// A frame on the fastest display. Events that come sooner wait for the next.
const FRAME: Duration = Duration::from_millis(8);

type Handler = Box<dyn FnMut(EventKind, &mut App)>;

/// The service, as the window sees it. Emits every event, for whoever needs
/// those of jobs that it did not start.
pub struct Backend {
    service: Arc<LocalService>,
    waiting: HashMap<JobId, Handler>,
    batches: usize,
    _pump: Task<()>,
}

struct Shared(Entity<Backend>);

impl Global for Shared {}
impl EventEmitter<Event> for Backend {}

impl Backend {
    /// Connects the window to a service.
    pub fn start(service: Arc<LocalService>, cx: &mut App) {
        let events = service.events();
        let backend = cx.new(|cx: &mut Context<Self>| {
            let pump = cx.spawn(async move |this, cx: &mut AsyncApp| {
                while let Some(first) = events.next().await {
                    let mut batch = vec![first];
                    while let Some(event) = events.try_next() {
                        batch.push(event);
                    }
                    let Some(backend) = this.upgrade() else { return };
                    cx.update(|cx| Self::apply(&backend, batch, cx));
                    cx.background_executor().timer(FRAME).await;
                }
            });
            Self { service, waiting: HashMap::new(), batches: 0, _pump: pump }
        });
        cx.set_global(Shared(backend));
    }

    /// The one that was started.
    pub fn of(cx: &App) -> Entity<Self> {
        cx.global::<Shared>().0.clone()
    }

    /// The service itself, for what needs no job.
    pub fn service(cx: &App) -> Arc<LocalService> {
        cx.global::<Shared>().0.read(cx).service.clone()
    }

    /// How often events were applied. For tests.
    pub fn batches(&self) -> usize {
        self.batches
    }

    /// Whether any job is not done yet.
    pub fn is_busy(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Starts a job. `heard` gets its events, up to `Finished` or `Failed`.
    pub fn send(
        cx: &mut App,
        command: Command,
        heard: impl FnMut(EventKind, &mut App) + 'static,
    ) -> JobId {
        Self::send_with(cx, command, Limits::default(), heard)
    }

    /// The same, with other limits.
    pub fn send_with(
        cx: &mut App,
        command: Command,
        limits: Limits,
        heard: impl FnMut(EventKind, &mut App) + 'static,
    ) -> JobId {
        let request = Request { actor: Actor::User, command, limits };
        Self::of(cx).update(cx, |this, _| {
            let job = this.service.submit(request);
            this.waiting.insert(job, Box::new(heard));
            job
        })
    }

    /// The same, for work that ends with the window.
    pub fn send_in(
        window: &Window,
        cx: &mut App,
        command: Command,
        mut heard: impl FnMut(EventKind, &mut Window, &mut App) + 'static,
    ) -> JobId {
        let window = window.window_handle();
        Self::send(cx, command, move |event, cx| {
            // Fails once the window is closed.
            let _ = window.update(cx, |_, window, cx| heard(event, window, cx));
        })
    }

    /// The same, for work around files.
    pub fn file(
        window: &Window,
        cx: &mut App,
        command: FileCommand,
        heard: impl FnMut(EventKind, &mut Window, &mut App) + 'static,
    ) -> JobId {
        Self::send_in(window, cx, Command::File(command), heard)
    }

    /// Does commands of which only the end matters, also while the app quits and
    /// no events are handed out any more. The future is done when all of them are.
    pub fn finish(cx: &App, commands: Vec<Command>) -> impl Future<Output = ()> + use<> {
        let service = Self::service(cx);
        let events = service.events();
        let send = |command| {
            service.submit(Request { actor: Actor::User, command, limits: Limits::default() })
        };
        let mut jobs: std::collections::HashSet<_> = commands.into_iter().map(send).collect();
        async move {
            while !jobs.is_empty()
                && let Some(event) = events.next().await
            {
                if matches!(event.kind, EventKind::Finished { .. } | EventKind::Failed(_)) {
                    jobs.remove(&event.job);
                }
            }
        }
    }

    /// Not a method on `&mut self`: what hears an event may send commands.
    fn apply(this: &Entity<Self>, batch: Vec<Event>, cx: &mut App) {
        this.update(cx, |this, _| this.batches += 1);
        for event in batch {
            let handler = this.update(cx, |this, cx| {
                cx.emit(event.clone());
                this.waiting.remove(&event.job)
            });
            let Some(mut handler) = handler else { continue };
            let last = matches!(event.kind, EventKind::Finished { .. } | EventKind::Failed(_));
            handler(event.kind, cx);
            if !last {
                this.update(cx, |this, _| this.waiting.insert(event.job, handler));
            }
        }
    }
}
