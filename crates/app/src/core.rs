//! What every part of the service shares.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use raptor_catalog::{Catalog, CatalogDelta, CatalogSnapshot, ServerSettings};
use raptor_db::{Engine, ssh::SshFiles};
use raptor_sql::Language;
use raptor_store::{
    CacheStore, CatalogSource, Favorite, FavoriteStore, Field, HistoryStore, Log, MemorySecrets,
    Profile, ProfileStore, RecentStore, ScratchStore, SecretStore, SessionStore, SettingsStore,
};

use crate::{
    Actor, Answer, EventKind, JobId, ProfileId, Question, ServiceError, TabId,
    connection::Connection,
    jobs::{Jobs, Stop, lock},
    pool::Pool,
    results::Results,
    run::Tab,
};

/// Builds the query language for one server's settings.
pub type Dialect = Arc<dyn Fn(&ServerSettings) -> Arc<dyn Language> + Send + Sync>;

/// A kind of database: how to connect, and its query language.
#[derive(Clone)]
pub struct EngineKind {
    /// Opens sessions.
    pub engine: Arc<dyn Engine>,
    /// Builds the query language.
    pub dialect: Dialect,
}

/// How long things wait, and how much they take. Only tests change it.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// The unit of a profile's idle time.
    pub minute: Duration,
    /// The least time between two refreshes when the window gets the focus.
    pub focus: Duration,
    /// The bytes that all results may take before the user is asked (RES-2).
    pub results: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            minute: Duration::from_secs(60),
            focus: Duration::from_secs(5 * 60),
            results: 1024 * 1024 * 1024,
        }
    }
}

pub(crate) struct Core {
    pub jobs: Jobs,
    /// By the name that profiles use. The first is the default.
    pub engines: Vec<(String, EngineKind)>,
    pub files: Option<Files>,
    pub secrets: Arc<dyn SecretStore>,
    /// Secrets that are kept only until the app closes.
    pub memory: MemorySecrets,
    pub ssh_files: SshFiles,
    pub timing: Timing,
    /// Profiles that are kept only until the app closes.
    pub unsaved: Mutex<HashMap<ProfileId, Profile>>,
    pub known: Mutex<HashMap<ProfileId, Known>>,
    pub connections: Mutex<HashMap<ProfileId, Arc<Connection>>>,
    /// Tabs that have run something.
    pub tabs: Mutex<HashMap<TabId, Arc<Tab>>>,
    last_run: AtomicU64,
    pub results: Results,
    /// Accepted suggestions, latest first.
    pub recent: Mutex<HashMap<ProfileId, Vec<String>>>,
    /// The favorite queries, once they are read.
    pub favorites: Mutex<Option<Arc<Vec<Favorite>>>>,
    questions: Mutex<HashMap<JobId, async_channel::Sender<Answer>>>,
    /// The completion that each kind of front end waits for (CNC-3).
    pub completing: Mutex<HashMap<Actor, Stop>>,
    /// Files and Keychain.
    pub storage: Pool,
    /// The statements that were run, and the favorites. One thread, so that a list
    /// has everything that ended before it was asked for.
    pub history: Pool,
}

/// The app's own files.
pub(crate) struct Files {
    pub profiles: ProfileStore,
    pub cache: CacheStore,
    /// Held while a cache file is written or deleted.
    pub cache_writer: Mutex<()>,
    pub recent: RecentStore,
    pub history: HistoryStore,
    pub favorites: FavoriteStore,
    /// Tabs' text that the user has not saved.
    pub scratch: ScratchStore,
    pub session: SessionStore,
    pub settings: SettingsStore,
    pub log: Log,
}

/// What is known of a profile's schema, connected or not.
#[derive(Clone)]
pub(crate) struct Known {
    pub catalog: Arc<Catalog>,
    pub source: CatalogSource,
    /// What could not be refreshed: a schema, or `None` for the names.
    pub stale: BTreeSet<Option<String>>,
    /// When everything was last read.
    pub refreshed: Option<SystemTime>,
}

impl Known {
    pub fn new(
        source: CatalogSource,
        catalog: CatalogSnapshot,
        refreshed: Option<SystemTime>,
    ) -> Self {
        Self { catalog: Arc::new(Catalog::new(catalog)), source, stale: BTreeSet::new(), refreshed }
    }
}

impl Core {
    pub fn new(
        engines: Vec<(String, EngineKind)>,
        files: Option<Files>,
        secrets: Arc<dyn SecretStore>,
        ssh_files: SshFiles,
        timing: Timing,
        known: HashMap<ProfileId, Known>,
    ) -> Self {
        Self {
            jobs: Jobs::default(),
            engines,
            files,
            secrets,
            memory: MemorySecrets::default(),
            ssh_files,
            timing,
            unsaved: Mutex::default(),
            known: Mutex::new(known),
            connections: Mutex::default(),
            tabs: Mutex::default(),
            last_run: AtomicU64::new(0),
            results: Results::new(timing.results),
            recent: Mutex::default(),
            favorites: Mutex::default(),
            questions: Mutex::default(),
            completing: Mutex::default(),
            // One may wait for the user to unlock the Keychain.
            storage: Pool::new("storage", 3),
            history: Pool::new("history", 1),
        }
    }

    /// A number for one execution.
    pub fn next_run(&self) -> u64 {
        self.last_run.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn engine(&self, name: &str) -> Result<EngineKind, ServiceError> {
        let found = self.engines.iter().find(|(n, _)| n == name).map(|(_, kind)| kind.clone());
        found.ok_or(ServiceError::NotFound)
    }

    pub fn catalog(&self, profile: &ProfileId) -> Option<Arc<CatalogSnapshot>> {
        lock(&self.known).get(profile).map(|known| known.catalog.snapshot())
    }

    /// Applies what was read. `covers` is the part that is now up to date.
    pub fn publish(
        &self,
        job: JobId,
        profile: &ProfileId,
        delta: CatalogDelta,
        covers: Option<Option<String>>,
    ) {
        let Some(catalog) = lock(&self.known).get(profile).map(|k| k.catalog.clone()) else {
            return;
        };
        // Takes a while, so without the lock that completion needs.
        let next = catalog.apply(delta);
        if let Some(known) = lock(&self.known).get_mut(profile) {
            known.stale.retain(|part| {
                let exists = part.as_ref().is_none_or(|name| next.schema(name).is_some());
                exists && covers.as_ref() != Some(part)
            });
        }
        self.announce(job, profile);
    }

    /// Remembers that a part could not be refreshed. The old catalog stays.
    pub fn mark_stale(&self, job: JobId, profile: &ProfileId, part: Option<String>) {
        let marked = match lock(&self.known).get_mut(profile) {
            Some(known) if known.catalog.snapshot().schemas().len() > 0 => {
                known.stale.insert(part);
                true
            }
            _ => false,
        };
        if marked {
            self.announce(job, profile);
        }
    }

    pub fn refreshed_all(&self, job: JobId, profile: &ProfileId) {
        if let Some(known) = lock(&self.known).get_mut(profile) {
            known.refreshed = Some(SystemTime::now());
        }
        self.announce(job, profile);
    }

    /// Tells everyone which catalog to use now.
    pub fn announce(&self, job: JobId, profile: &ProfileId) {
        let event = lock(&self.known).get(profile).map(|known| EventKind::CatalogChanged {
            profile: profile.clone(),
            version: known.catalog.snapshot().version(),
            stale: !known.stale.is_empty(),
            refreshed: known.refreshed,
        });
        if let Some(event) = event {
            self.jobs.emit(job, event);
        }
    }

    /// Writes a profile's schema to disk, if that is wanted. Blocks.
    pub fn save_cache(&self, id: &ProfileId) {
        let Some(files) = &self.files else { return };
        // With the lock, a deleted profile's cache cannot come back.
        let _writing = lock(&files.cache_writer);
        // Never for a profile that is not saved: nothing would delete it.
        let allowed = files
            .profiles
            .list()
            .is_ok_and(|profiles| profiles.iter().any(|p| p.id == id.0 && p.cache_schema));
        let known = lock(&self.known).get(id).cloned();
        // Before the first full load there is no time to show, so it is not worth
        // keeping.
        if allowed
            && let Some(Known { catalog, source, refreshed: Some(refreshed), .. }) = known
            && files.cache.save(&id.0, &source, &catalog.snapshot(), refreshed).is_err()
        {
            files.log.write("cache_not_saved", &[]);
        }
    }

    pub fn log(self: &Arc<Self>, event: &'static str, fields: Vec<Field>) {
        if self.files.is_some() {
            let core = self.clone();
            self.storage.spawn(move || {
                if let Some(files) = &core.files {
                    files.log.write(event, &fields);
                }
            });
        }
    }

    /// Asks the user, and waits for as long as it takes.
    pub async fn ask(
        &self,
        job: JobId,
        stop: &Stop,
        question: Question,
    ) -> Result<Answer, ServiceError> {
        let (sender, answer) = async_channel::bounded(1);
        lock(&self.questions).insert(job, sender);
        self.jobs.emit(job, EventKind::Asked(question));
        let answer = stop.or(answer.recv()).await;
        lock(&self.questions).remove(&job);
        answer?.map_err(|_| ServiceError::Cancelled)
    }

    /// Passes an answer on. Fails if the job asks nothing.
    pub fn answer(&self, job: JobId, answer: Answer) -> Result<(), ServiceError> {
        let asked = lock(&self.questions).remove(&job).ok_or(ServiceError::NotFound)?;
        asked.try_send(answer).map_err(|_| ServiceError::NotFound)
    }

    /// Removes a connection whose loader has ended.
    pub fn forget(&self, connection: &Arc<Connection>) {
        let mut connections = lock(&self.connections);
        if connections.get(&connection.id).is_some_and(|c| Arc::ptr_eq(c, connection)) {
            connections.remove(&connection.id);
        }
    }
}
