//! A connected profile: how to open sessions for it, and the background loader
//! that keeps its schema up to date on a session of its own.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use raptor_catalog::{LoadStage, SchemaChange, ServerSettings};
use raptor_db::{
    DbError, Direct, ErrorKind, IntrospectScope, IntrospectStep, LoadQueue, ServerInfo, Session,
    Stage, Transport, secrecy::SecretString, spawn, ssh::SshTunnel, timeout,
};
use raptor_sql::Language;
use raptor_store::{Field, MemorySecrets, Profile, SecretKind, SecretStore, SshLogin};

use crate::{
    Answer, EventKind, JobId, ProfileId, Question, ServiceError,
    core::{Core, EngineKind},
    jobs::{Stop, lock, panicked},
    profiles,
};

/// How long a session may take to say goodbye.
const GOODBYE: Duration = Duration::from_secs(1);

/// A profile in use. Keeps the settings it started with.
pub(crate) struct Connection {
    pub id: ProfileId,
    pub profile: Profile,
    pub kind: EngineKind,
    /// Secrets for this connection only, before those saved.
    given: MemorySecrets,
    /// Settings that are only being tried out: keep nothing.
    trial: bool,
    /// Locked while opening, so that two sessions never ask the same question.
    way: async_lock::Mutex<Option<Way>>,
    /// The same transport, to close it without waiting (CON-4).
    transport: Mutex<Option<Arc<dyn Transport>>>,
    state: Mutex<State>,
    wake: async_channel::Sender<()>,
    woken: async_channel::Receiver<()>,
    /// Ends the loader wherever it is.
    pub abort: Stop,
    /// The loader has been asked for something.
    loads: AtomicBool,
    /// Set once the loader has ended.
    ended: Stop,
}

/// How to reach the server.
#[derive(Clone)]
struct Way {
    transport: Arc<dyn Transport>,
    tunnel: Option<Arc<SshTunnel>>,
}

#[derive(Default)]
struct State {
    todo: VecDeque<Todo>,
    queue: LoadQueue,
    /// Every job that the loader must end.
    owed: Vec<JobId>,
    /// When each schema was last refreshed.
    refreshed: HashMap<String, Instant>,
    /// Whether the loader has a session.
    open: bool,
    closing: bool,
}

/// Something for the loader to do.
pub(crate) struct Todo {
    pub job: JobId,
    pub stop: Stop,
    pub work: Work,
}

pub(crate) enum Work {
    /// Log in, and load everything unless that has been done.
    Connect,
    /// Load everything again.
    Everything,
    /// Load these schemas again. Names that are no schema are ignored.
    Schemas(Vec<String>),
    /// One step for one object.
    Part(IntrospectStep, IntrospectScope),
}

enum Next {
    Todo(Todo),
    Schema(String),
    Nothing,
    Close,
}

impl Connection {
    pub fn new(id: ProfileId, profile: Profile, kind: EngineKind) -> Self {
        let (wake, woken) = async_channel::bounded(1);
        Self {
            id,
            profile,
            kind,
            given: MemorySecrets::default(),
            trial: false,
            way: async_lock::Mutex::default(),
            transport: Mutex::default(),
            state: Mutex::default(),
            wake,
            woken,
            abort: Stop::default(),
            loads: AtomicBool::new(false),
            ended: Stop::default(),
        }
    }

    /// For trying out settings with the secrets typed so far.
    pub fn trial(profile: Profile, kind: EngineKind, given: MemorySecrets) -> Self {
        let id = ProfileId(profile.id.clone());
        Self { given, trial: true, ..Self::new(id, profile, kind) }
    }

    /// Starts the loader.
    pub fn start(self: &Arc<Self>, core: &Arc<Core>) {
        let mut loader = spawn(load(core.clone(), self.clone()));
        let (core, connection) = (core.clone(), self.clone());
        spawn(async move {
            let result = connection.abort.or(&mut loader).await;
            loader.stop();
            let reason = match result {
                Ok(Err(_)) => panicked(),
                _ => ServiceError::Cancelled,
            };
            lock(&connection.state).closing = true;
            core.forget(&connection);
            let owed = std::mem::take(&mut lock(&connection.state).owed);
            for job in owed {
                core.jobs.end(job, Err(reason.clone()));
            }
            connection.ended.set();
        });
    }

    /// Hands work to the loader, which ends the job. False if it is closing.
    pub fn push(&self, core: &Core, todo: Todo) -> bool {
        let mut state = lock(&self.state);
        if state.closing {
            return false;
        }
        state.owed.retain(|&job| core.jobs.is_running(job));
        state.owed.push(todo.job);
        state.todo.push_back(todo);
        self.loads.store(true, Ordering::Relaxed);
        drop(state);
        self.wake();
        true
    }

    fn wake(&self) {
        // Full means that it is awake already.
        let _ = self.wake.try_send(());
    }

    /// The query language for a session's settings.
    pub fn language(&self, settings: &ServerSettings) -> Arc<dyn Language> {
        (self.kind.dialect)(settings)
    }

    /// Whether the schema is being kept up to date, so not if somebody only runs
    /// statements.
    pub fn is_loading(&self) -> bool {
        self.loads.load(Ordering::Relaxed)
    }

    pub fn move_to_front(&self, schema: &str) {
        lock(&self.state).queue.move_to_front(schema);
    }

    /// Whether the schema was not refreshed for this long. If so, it counts as
    /// refreshed from now on, so that a server that is away is not asked again
    /// and again.
    pub fn is_due(&self, schema: &str, after: Duration) -> bool {
        let mut state = lock(&self.state);
        let due = state.refreshed.get(schema).is_none_or(|last| last.elapsed() >= after);
        if due {
            state.refreshed.insert(schema.into(), Instant::now());
        }
        due
    }

    pub fn is_open(&self) -> bool {
        lock(&self.state).open
    }

    /// Closes the session and the tunnel, politely if that is quick.
    pub async fn close(&self, core: &Core) {
        let owed = {
            let mut state = lock(&self.state);
            state.closing = true;
            state.owed.clone()
        };
        owed.into_iter().for_each(|job| core.jobs.cancel(job));
        self.wake();
        if timeout(GOODBYE, self.ended.wait()).await.is_none() {
            self.abort.set();
            self.ended.wait().await;
        }
        self.close_tunnel();
    }

    /// Closes the tunnel at once, and with it every session through it.
    pub fn close_tunnel(&self) {
        if let Some(transport) = &*lock(&self.transport) {
            transport.close();
        }
    }

    fn next(&self) -> Next {
        let mut state = lock(&self.state);
        if state.closing {
            return Next::Close;
        }
        match state.todo.pop_front() {
            Some(todo) => Next::Todo(todo),
            None => state.queue.take_next().map_or(Next::Nothing, Next::Schema),
        }
    }
}

/// Opening sessions, for whatever they are used.
impl Core {
    /// Opens a session and asks the user whatever is needed for it.
    pub async fn open(
        self: &Arc<Self>,
        connection: &Connection,
        profile: &Profile,
        job: JobId,
        stop: &Stop,
    ) -> Result<Box<dyn Session>, ServiceError> {
        let mut way = stop.or(connection.way.lock()).await?;
        let mut asked = Vec::new();
        let started = Instant::now();
        loop {
            let result = self.attempt(connection, profile, &mut way, &mut asked, job, stop).await;
            let error = match result {
                Ok(session) => {
                    self.remember(connection, asked, job).await?;
                    let version = session.server().settings.version;
                    let time = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    self.log(
                        "connected",
                        vec![
                            Field::Job(job.0),
                            Field::Milliseconds(time),
                            Field::Server(version.major, version.minor, version.patch),
                        ],
                    );
                    return Ok(session);
                }
                Err(ServiceError::Database(error)) => error,
                Err(error) => {
                    forget(&connection.given, &asked);
                    return Err(error);
                }
            };
            match &error.kind {
                ErrorKind::HostKeyUnknown { fingerprint } => {
                    let question = Question::HostKey {
                        message: error.message.clone(),
                        fingerprint: fingerprint.clone(),
                    };
                    match self.ask(job, stop, question).await? {
                        Answer::TrustHost => {
                            if let Some(tunnel) = way.as_ref().and_then(|w| w.tunnel.as_ref()) {
                                tunnel.approve(fingerprint);
                            }
                            continue;
                        }
                        _ => return Err(ServiceError::Cancelled),
                    }
                }
                ErrorKind::PassphraseNeeded => {
                    self.ask_secret(connection, SecretKind::KeyPassphrase, &mut asked, job, stop)
                        .await?;
                    *way = None;
                    continue;
                }
                _ => {}
            }
            // What was typed may be wrong, so ask again next time.
            forget(&connection.given, &asked);
            let wrong: &[SecretKind] = match error.stage {
                Stage::SshLogin => {
                    *way = None;
                    &[SecretKind::SshPassword, SecretKind::KeyPassphrase]
                }
                Stage::DatabaseLogin => &[SecretKind::DatabasePassword],
                _ => &[],
            };
            for kind in wrong {
                let _ = self.memory.delete(&connection.id.0, *kind);
            }
            self.log_failure("connect_failed", job, &error);
            return Err(ServiceError::Database(error));
        }
    }

    async fn attempt(
        self: &Arc<Self>,
        connection: &Connection,
        profile: &Profile,
        way: &mut Option<Way>,
        asked: &mut Vec<Asked>,
        job: JobId,
        stop: &Stop,
    ) -> Result<Box<dyn Session>, ServiceError> {
        let Way { transport, .. } = match way {
            Some(way) => way.clone(),
            None => {
                let new = match &profile.ssh {
                    None => Way { transport: Arc::new(Direct), tunnel: None },
                    Some(ssh) => {
                        let password = match profiles::needed_for_ssh(ssh) {
                            Some(kind) => {
                                Some(self.secret(connection, kind, asked, job, stop).await?)
                            }
                            None => None,
                        };
                        let passphrase = match ssh.login {
                            SshLogin::Password => None,
                            _ => self.saved(connection, SecretKind::KeyPassphrase, stop).await?,
                        };
                        let settings = profiles::tunnel(profile, ssh, password, passphrase);
                        let tunnel = Arc::new(SshTunnel::new(settings, self.ssh_files.clone()));
                        Way { transport: tunnel.clone(), tunnel: Some(tunnel) }
                    }
                };
                *lock(&connection.transport) = Some(new.transport.clone());
                way.insert(new).clone()
            }
        };
        let kind = SecretKind::DatabasePassword;
        let password = self.secret(connection, kind, asked, job, stop).await?;
        let spec = profiles::spec(profile, password);
        let server = profiles::server(profile);
        let work = async {
            let route = transport.open(&server).await?;
            connection.kind.engine.connect(&spec, route).await
        };
        stop.or(work).await?.map_err(ServiceError::Database)
    }

    /// A secret from memory or the Keychain.
    async fn saved(
        self: &Arc<Self>,
        connection: &Connection,
        kind: SecretKind,
        stop: &Stop,
    ) -> Result<Option<SecretString>, ServiceError> {
        let id = connection.id.0.clone();
        for memory in [&connection.given, &self.memory] {
            if let Ok(Some(secret)) = memory.get(&id, kind) {
                return Ok(Some(secret));
            }
        }
        let secrets = self.secrets.clone();
        // May take long: macOS can ask the user for permission.
        let found = stop.or(self.storage.wait(move || secrets.get(&id, kind))).await??;
        // Without a usable Keychain the user is asked instead.
        Ok(found.unwrap_or(None))
    }

    async fn secret(
        self: &Arc<Self>,
        connection: &Connection,
        kind: SecretKind,
        asked: &mut Vec<Asked>,
        job: JobId,
        stop: &Stop,
    ) -> Result<SecretString, ServiceError> {
        match self.saved(connection, kind, stop).await? {
            Some(secret) => Ok(secret),
            None => self.ask_secret(connection, kind, asked, job, stop).await,
        }
    }

    async fn ask_secret(
        &self,
        connection: &Connection,
        kind: SecretKind,
        asked: &mut Vec<Asked>,
        job: JobId,
        stop: &Stop,
    ) -> Result<SecretString, ServiceError> {
        match self.ask(job, stop, Question::Secret(kind)).await? {
            Answer::Secret { secret, remember } => {
                let _ = connection.given.set(&connection.id.0, kind, &secret.0);
                asked.push(Asked {
                    profile: connection.id.0.clone(),
                    kind,
                    secret: secret.0.clone(),
                    remember,
                });
                Ok(secret.0)
            }
            _ => Err(ServiceError::Cancelled),
        }
    }

    /// Keeps the answers that have worked.
    async fn remember(
        self: &Arc<Self>,
        connection: &Connection,
        asked: Vec<Asked>,
        job: JobId,
    ) -> Result<(), ServiceError> {
        if connection.trial {
            return Ok(());
        }
        forget(&connection.given, &asked);
        for answer in asked {
            let mut kept = false;
            if answer.remember {
                let secrets = self.secrets.clone();
                let Asked { profile, kind, secret, .. } = answer.clone();
                let saved = self.storage.wait(move || secrets.set(&profile, kind, &secret)).await?;
                kept = saved.is_ok();
                if !kept {
                    self.jobs.emit(job, EventKind::SecretsNotSaved);
                }
            }
            if !kept {
                let _ = self.memory.set(&answer.profile, answer.kind, &answer.secret);
            }
        }
        Ok(())
    }

    fn log_failure(self: &Arc<Self>, event: &'static str, job: JobId, error: &DbError) {
        let stage = match error.stage {
            Stage::SshReach => "ssh_reach",
            Stage::SshLogin => "ssh_login",
            Stage::DatabaseReach => "database_reach",
            Stage::DatabaseLogin => "database_login",
            Stage::Statement => "statement",
        };
        let mut fields = vec![Field::Job(job.0), Field::Stage(stage)];
        fields.extend(error.code.as_ref().and_then(|c| c.parse().ok()).map(Field::Code));
        self.log(event, fields);
    }
}

/// An answer of the user, until it has worked.
#[derive(Clone)]
struct Asked {
    profile: String,
    kind: SecretKind,
    secret: SecretString,
    remember: bool,
}

fn forget(memory: &MemorySecrets, asked: &[Asked]) {
    for answer in asked {
        let _ = memory.delete(&answer.profile, answer.kind);
    }
}

/// A job that ends when the queue is empty.
struct Waiting {
    job: JobId,
    stop: Stop,
    failed: Option<ServiceError>,
}

struct Loader {
    core: Arc<Core>,
    connection: Arc<Connection>,
    /// For reading the schema, and nothing else.
    session: Option<Box<dyn Session>>,
    /// The queue is empty whenever this is.
    waiting: Vec<Waiting>,
    /// Everything has been loaded once since the profile was connected.
    whole: bool,
    /// The cache on disk is behind.
    changed: bool,
}

async fn load(core: Arc<Core>, connection: Arc<Connection>) {
    let mut loader = Loader {
        core,
        connection,
        session: None,
        waiting: Vec::new(),
        whole: false,
        changed: false,
    };
    loop {
        loader.drop_cancelled();
        match loader.connection.next() {
            Next::Todo(todo) => loader.start(todo).await,
            Next::Schema(name) => loader.next_schema(name).await,
            Next::Nothing => {
                loader.finish().await;
                loader.rest().await;
            }
            Next::Close => break,
        }
    }
    loader.save().await;
    loader.close().await;
}

impl Loader {
    /// Ends the jobs that nobody waits for any more, and the loading with them.
    fn drop_cancelled(&mut self) {
        let before = self.waiting.len();
        self.waiting.retain(|waiting| {
            let stopped = waiting.stop.is_set();
            if stopped {
                self.core.jobs.end(waiting.job, Err(ServiceError::Cancelled));
            }
            !stopped
        });
        if before > 0 && self.waiting.is_empty() {
            lock(&self.connection.state).queue = LoadQueue::default();
        }
    }

    async fn start(&mut self, todo: Todo) {
        let Todo { job, stop, work } = todo;
        let result = self.perform(job, &stop, work).await;
        match result {
            Ok(true) => self.core.jobs.end(job, Ok(None)),
            Ok(false) => self.waiting.push(Waiting { job, stop, failed: None }),
            Err(error) => self.core.jobs.end(job, Err(error)),
        }
    }

    /// Whether the job is done. If not, it waits for the queue.
    async fn perform(&mut self, job: JobId, stop: &Stop, work: Work) -> Result<bool, ServiceError> {
        if stop.is_set() {
            return Err(ServiceError::Cancelled);
        }
        self.ready(job, stop).await?;
        match work {
            Work::Connect => {
                if let Some(session) = &self.session {
                    let ServerInfo { version_text, encrypted, .. } = session.server().clone();
                    let profile = self.connection.id.clone();
                    let server_version = version_text;
                    let event = EventKind::Connected { profile, server_version, encrypted };
                    self.core.jobs.emit(job, event);
                }
                if self.whole {
                    return Ok(true);
                }
                if self.waiting.is_empty() {
                    self.everything(job, stop).await?;
                }
                Ok(false)
            }
            Work::Everything => {
                self.everything(job, stop).await?;
                Ok(false)
            }
            Work::Schemas(names) => {
                self.schemas(job, stop, names).await?;
                Ok(true)
            }
            Work::Part(step, scope) => {
                self.read(job, stop, step, scope).await?;
                Ok(true)
            }
        }
    }

    /// Makes sure that there is a session that works.
    async fn ready(&mut self, job: JobId, stop: &Stop) -> Result<(), ServiceError> {
        if let Some(session) = &mut self.session {
            if session.ping().await.is_ok() {
                return Ok(());
            }
            self.lose();
        }
        // It only reads, and must work even if the default schema is gone.
        let profile =
            Profile { read_only: true, default_schema: None, ..self.connection.profile.clone() };
        let opened = self.core.open(&self.connection, &profile, job, stop).await;
        match opened {
            Ok(session) => {
                self.session = Some(session);
                lock(&self.connection.state).open = true;
                Ok(())
            }
            Err(error) => {
                if error != ServiceError::Cancelled {
                    self.core.mark_stale(job, &self.connection.id, None);
                }
                Err(error)
            }
        }
    }

    fn lose(&mut self) {
        self.session = None;
        lock(&self.connection.state).open = false;
    }

    /// Reads names, and puts every schema in the queue.
    async fn everything(&mut self, job: JobId, stop: &Stop) -> Result<(), ServiceError> {
        let complete =
            self.read(job, stop, IntrospectStep::Names, IntrospectScope::AllSchemas).await?;
        let Some(catalog) = self.core.catalog(&self.connection.id) else { return Ok(()) };
        let names = catalog.schemas().map(|s| s.name().to_owned());
        let names = names.filter(|name| !complete.contains(name));
        let first = self.connection.profile.default_schema.as_deref();
        lock(&self.connection.state).queue = LoadQueue::new(names, first);
        Ok(())
    }

    /// Reads names, then the structure of some schemas and of new ones.
    async fn schemas(
        &mut self,
        job: JobId,
        stop: &Stop,
        names: Vec<String>,
    ) -> Result<(), ServiceError> {
        let complete =
            self.read(job, stop, IntrospectStep::Names, IntrospectScope::AllSchemas).await?;
        let Some(catalog) = self.core.catalog(&self.connection.id) else { return Ok(()) };
        let mut wanted: Vec<String> = Vec::new();
        let asked = names.iter().filter_map(|name| catalog.schema(name));
        // While the first load is on its way, the queue holds the new ones.
        let new = catalog.schemas().filter(|s| self.whole && s.stage() == LoadStage::Names);
        for schema in asked.chain(new) {
            if !complete.contains(schema.name()) && !wanted.iter().any(|w| w == schema.name()) {
                wanted.push(schema.name().into());
            }
        }
        let mut failed = None;
        for name in wanted {
            if stop.is_set() {
                return Err(ServiceError::Cancelled);
            }
            let scope = IntrospectScope::Schema(name);
            if let Err(error) = self.read(job, stop, IntrospectStep::Structure, scope).await {
                failed.get_or_insert(error);
                if self.session.is_none() {
                    break;
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Loads one schema from the queue.
    async fn next_schema(&mut self, name: String) {
        let Some(Waiting { job, stop, .. }) = self.waiting.first() else { return };
        let (job, stop) = (*job, stop.clone());
        let mut result = Ok(());
        if self.session.is_none() {
            result = self.ready(job, &stop).await;
        }
        if result.is_ok() {
            let scope = IntrospectScope::Schema(name.clone());
            result = self.read(job, &stop, IntrospectStep::Structure, scope).await.map(drop);
        }
        let Err(error) = result else { return };
        if error == ServiceError::Cancelled {
            // Other jobs may still wait for it.
            let mut state = lock(&self.connection.state);
            state.queue.add(name.clone());
            state.queue.move_to_front(&name);
            return;
        }
        for waiting in &mut self.waiting {
            waiting.failed.get_or_insert_with(|| error.clone());
        }
        // Without a server the others would fail too.
        if self.session.is_none() {
            lock(&self.connection.state).queue = LoadQueue::default();
        }
    }

    /// Reads one part and publishes it. Returns the schemas that came complete
    /// with it. On failure the old part stays, marked as stale (CAT-8).
    async fn read(
        &mut self,
        job: JobId,
        stop: &Stop,
        step: IntrospectStep,
        scope: IntrospectScope,
    ) -> Result<HashSet<String>, ServiceError> {
        let Some(session) = &mut self.session else { return Err(ServiceError::NotConnected) };
        let covers = match (&step, &scope) {
            (IntrospectStep::Structure, IntrospectScope::Schema(name)) => Some(name.clone()),
            _ => None,
        };
        let whole_part = !matches!(scope, IntrospectScope::Object { .. });
        let Ok(result) = stop.or(session.introspect(step, scope)).await else {
            // Half an answer is still on its way, so it cannot be used again.
            self.lose();
            return Err(ServiceError::Cancelled);
        };
        match result {
            Ok(delta) => {
                let complete = delta.changes.iter().filter_map(|change| match change {
                    SchemaChange::Structure(def) => Some(def.name.clone()),
                    _ => None,
                });
                let complete = complete.collect();
                if let Some(name) = &covers {
                    lock(&self.connection.state).refreshed.insert(name.clone(), Instant::now());
                }
                let covers = whole_part.then_some(covers);
                self.core.publish(job, &self.connection.id, delta, covers);
                self.changed = true;
                Ok(complete)
            }
            Err(error) => {
                if error.kind == ErrorKind::ConnectionLost {
                    self.lose();
                }
                self.core.log_failure("refresh_failed", job, &error);
                if whole_part {
                    self.core.mark_stale(job, &self.connection.id, covers);
                }
                Err(ServiceError::Database(error))
            }
        }
    }

    /// Ends the jobs that waited for the queue.
    async fn finish(&mut self) {
        if let Some(first) = self.waiting.first()
            && self.waiting.iter().all(|w| w.failed.is_none())
        {
            self.whole = true;
            self.core.refreshed_all(first.job, &self.connection.id);
        }
        for waiting in self.waiting.drain(..) {
            self.core.jobs.end(waiting.job, waiting.failed.map_or(Ok(None), Err));
        }
        self.save().await;
    }

    async fn save(&mut self) {
        if std::mem::take(&mut self.changed) {
            let (core, id) = (self.core.clone(), self.connection.id.clone());
            // Disconnecting waits for this too.
            let _ = self.core.storage.wait(move || core.save_cache(&id)).await;
        }
    }

    /// Waits for work, and closes the session if none comes.
    async fn rest(&mut self) {
        let woken = self.connection.woken.recv();
        let minutes = self.connection.profile.idle_minutes;
        let idle = self.core.timing.minute.saturating_mul(minutes);
        // Zero turns it off.
        if self.session.is_none() || minutes == 0 {
            let _ = woken.await;
        } else if timeout(idle, woken).await.is_none() {
            self.close().await;
        }
    }

    async fn close(&mut self) {
        if let Some(session) = self.session.take() {
            lock(&self.connection.state).open = false;
            let _ = timeout(GOODBYE, session.close()).await;
        }
    }
}
