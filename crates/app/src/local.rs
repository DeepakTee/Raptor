//! The service that runs inside this process.

use std::{
    io,
    sync::{Arc, Mutex},
};

use raptor_catalog::CatalogSnapshot;
use raptor_db::{
    Capabilities, Explains, IntrospectScope, IntrospectStep,
    mysql::MySqlEngine,
    postgres::PostgresEngine,
    spawn,
    ssh::{SshConfig, SshFiles},
};
use raptor_sql::{
    CompletionRequest, Language, NamedQuery, Span, TokenKind, ValueHint, mysql::MySql,
    postgres::Postgres,
};
use raptor_store::{
    CacheStore, CatalogSource, FavoriteStore, Folders, HistoryStore, Keychain, Log, MemorySecrets,
    Profile, ProfileStore, RecentStore, ScratchStore, SecretKind, SecretStore, SessionStore,
    SettingsStore, StoreError,
};

use crate::{
    Command, EventKind, EventStream, Inspection, JobId, PRODUCT_NAME, ProfileId, Request,
    ResultHandle, RunPart, Secret, Selection, Service, ServiceError, StoredResult, Timing,
    connection::{Connection, Todo, Work},
    core::{Core, EngineKind, Files, Known},
    jobs::{Progress, Stop, lock, panicked},
    keys::Follow,
    policy::{self, Asked, Circumstances, Plans, Purpose},
    pool::Pool,
    profiles,
    results::{self, Tally, Wish, Writer},
    run::{self, Run},
};

/// Statements in one answer to `ListHistory`.
const MOST_HISTORY: usize = 5000;
/// Rows in one answer to `FetchRows`.
const MOST_ROWS: u64 = 10_000;

/// What a service starts with. The default knows every engine, and keeps
/// nothing when it ends.
pub struct Setup {
    /// The kinds of database, by the name that profiles use for them.
    pub engines: Vec<(String, EngineKind)>,
    /// Where to keep profiles, the schema cache and logs. Nowhere, if not set.
    pub folders: Option<Folders>,
    /// Where to keep passwords.
    pub secrets: Arc<dyn SecretStore>,
    /// The user's SSH files.
    pub ssh_files: SshFiles,
    /// Schemas that are known without connecting.
    pub catalogs: Vec<(ProfileId, CatalogSnapshot)>,
    /// How long things wait.
    pub timing: Timing,
}

impl Default for Setup {
    fn default() -> Self {
        let mysql = EngineKind {
            engine: Arc::new(MySqlEngine::default()),
            dialect: Arc::new(|settings| Arc::new(MySql::new(settings))),
        };
        let postgres = EngineKind {
            engine: Arc::new(PostgresEngine::default()),
            dialect: Arc::new(|settings| Arc::new(Postgres::new(settings))),
        };
        Self {
            engines: vec![("mysql".into(), mysql), ("postgres".into(), postgres)],
            folders: None,
            secrets: Arc::new(MemorySecrets::default()),
            ssh_files: SshFiles::of_user(),
            catalogs: Vec::new(),
            timing: Timing::default(),
        }
    }
}

impl Setup {
    /// The app as the user has it, with their profiles and the Keychain.
    pub fn of_user() -> io::Result<Self> {
        Ok(Self {
            folders: Some(Folders::for_app(PRODUCT_NAME)?),
            secrets: Arc::new(Keychain::new(PRODUCT_NAME)),
            ..Self::default()
        })
    }
}

/// The real [`Service`]. Dropping it closes every session and event stream.
pub struct LocalService {
    core: Arc<Core>,
    /// Kept apart from other work, so that nothing can hold up typing.
    completion: Pool,
    /// One thread, so that commands take effect in the order they were sent.
    commands: Pool,
    /// One more, so that a slow server or a Keychain prompt cannot hold up saving.
    files: Pool,
    /// Sorting, copying and exporting.
    results: Pool,
}

impl LocalService {
    /// Starts the service and its threads.
    pub fn new(setup: Setup) -> Self {
        let engine = setup.engines.first().map(|(name, _)| name.clone()).unwrap_or_default();
        let source = CatalogSource { engine, database: None };
        let known = setup.catalogs.into_iter();
        let known = known.map(|(id, catalog)| (id, Known::new(source.clone(), catalog, None)));
        let files = setup.folders.and_then(|folders| {
            // Fails only if the data folder is not writable. Then every command
            // that needs files says so.
            Some(Files {
                scratch: ScratchStore::new(&folders).ok()?,
                session: SessionStore::new(&folders),
                settings: SettingsStore::new(&folders),
                profiles: ProfileStore::new(&folders),
                cache: CacheStore::new(&folders),
                cache_writer: Mutex::default(),
                recent: RecentStore::new(&folders),
                history: HistoryStore::new(&folders),
                favorites: FavoriteStore::new(&folders),
                log: Log::new(&folders),
            })
        });
        let core = Core::new(
            setup.engines,
            files,
            setup.secrets,
            setup.ssh_files,
            setup.timing,
            known.collect(),
        );
        Self {
            core: Arc::new(core),
            completion: Pool::new("completion", 2),
            commands: Pool::new("commands", 1),
            files: Pool::new("files", 1),
            results: Pool::new("results", 2),
        }
    }

    /// A profile's schema as it is now. Never waits.
    pub fn catalog(&self, profile: &ProfileId) -> Option<Arc<CatalogSnapshot>> {
        self.core.catalog(profile)
    }

    /// Changes a profile's schema as reading it from a server would. For tests.
    #[cfg(feature = "samples")]
    pub fn learn(&self, profile: &ProfileId, delta: raptor_catalog::CatalogDelta) {
        let (job, stop) = self.core.jobs.start();
        let engine = self.core.engines.first().map(|(name, _)| name.clone()).unwrap_or_default();
        let source = CatalogSource { engine, database: None };
        lock(&self.core.known)
            .entry(profile.clone())
            .or_insert_with(|| Known::new(source, CatalogSnapshot::default(), None));
        self.core.jobs.run(job, || {
            drop(stop);
            self.core.publish(job, profile, delta, None);
            Ok(Progress::Done)
        });
    }

    /// The kinds of database, by the name that profiles use, and what each can do.
    pub fn engines(&self) -> Vec<(String, Capabilities)> {
        let engines = self.core.engines.iter();
        engines.map(|(name, kind)| (name.clone(), kind.engine.capabilities().clone())).collect()
    }

    /// A result, for reading what is on the screen without waiting for an event.
    /// Every call on it is quick.
    pub fn result(&self, result: ResultHandle) -> Option<Arc<StoredResult>> {
        self.core.results.get(result)
    }
}

impl Drop for LocalService {
    fn drop(&mut self) {
        // The loaders hold the core, so they must end for the streams to end.
        self.core.jobs.cancel_all();
        for (_, connection) in lock(&self.core.connections).drain() {
            connection.abort.set();
        }
        for (_, tab) in lock(&self.core.tabs).drain() {
            tab.abort();
        }
    }
}

impl Service for LocalService {
    fn submit(&self, request: Request) -> JobId {
        let (job, stop) = self.core.jobs.start();
        let core = self.core.clone();
        let quick = matches!(
            request.command,
            Command::Complete { .. }
                | Command::Define { .. }
                | Command::Describe { .. }
                | Command::Inspect { .. }
        );
        if let Command::Complete { .. } = request.command {
            let older = lock(&core.completing).insert(request.actor, stop.clone());
            if let Some(older) = older {
                older.set();
            }
        }
        // Now, because the threads may take commands in another order.
        let wish = match &request.command {
            Command::SortResult { result, by } => Some((*result, Wish::Sort(*by))),
            Command::FilterResult { result, find } => Some((*result, Wish::Filter(find.clone()))),
            Command::SearchResult { result, find } => Some((*result, Wish::Search(find.clone()))),
            _ => None,
        };
        if let Some((result, wish)) = wish
            && let Some(result) = core.results.get(result)
        {
            result.ask(wish, job, stop.clone());
        }
        // The next run may come right behind it.
        if let Command::PinResult { result, pinned } = request.command
            && let Some(result) = core.results.get(result)
        {
            result.pin(pinned);
        }
        // At once, because what these are for may keep the threads busy.
        if let Command::Cancel { .. } | Command::Answer { .. } | Command::Suspend = request.command
        {
            self.core.jobs.run(job, || core.perform(job, stop, request));
            return job;
        }
        let pool = match request.command {
            Command::File(_) => &self.files,
            Command::ListHistory
            | Command::ClearHistory
            | Command::ListFavorites
            | Command::SaveFavorite { .. }
            | Command::DeleteFavorite { .. } => &self.core.history,
            _ if quick => &self.completion,
            Command::FetchRows { .. }
            | Command::SortResult { .. }
            | Command::SearchResult { .. }
            | Command::FilterResult { .. }
            | Command::CopyResult { .. }
            | Command::ExportResult { .. } => &self.results,
            _ => &self.commands,
        };
        pool.spawn(move || core.jobs.run(job, || core.perform(job, stop, request)));
        job
    }

    fn events(&self) -> EventStream {
        self.core.jobs.listen()
    }
}

fn files(error: StoreError) -> ServiceError {
    ServiceError::Files(error.to_string())
}

impl Core {
    /// What the gate asks about statements.
    fn circumstances(&self, run: Asked<'_>) -> Circumstances {
        // Without a language nothing can run anyway.
        let planned = self.language(Some(run.profile)).map(|language| {
            run::plan(
                &*language,
                run.text,
                run.part,
                run.values,
                &|statement, place| {
                    self.value_hint(&*language, run.profile, run.schema, statement, place)
                },
                run.purpose,
            )
        });
        let planned = planned.unwrap_or(Ok(Vec::new()));
        let engine = self.profile(run.profile).and_then(|p| self.engine(&p.engine));
        let known = engine.map(|kind| kind.engine.capabilities().clone()).ok();
        let tab = lock(&self.tabs).get(&run.tab).cloned();
        Circumstances {
            read_only: self.is_read_only(run.profile),
            // Without a profile, the rest finds out.
            plans: Plans {
                explains: known.as_ref().map_or(Explains::MeasuresAll, |known| known.explain),
                guards_every: known.is_some_and(|known| known.guards_every_plan),
                in_transaction: tab.is_some_and(|tab| tab.in_transaction(run.profile)),
            },
            planned,
        }
    }

    /// What the schema says about the value of a placeholder.
    pub fn value_hint(
        &self,
        language: &dyn Language,
        profile: &ProfileId,
        schema: Option<&str>,
        statement: &str,
        place: Span,
    ) -> ValueHint {
        let catalog = self.catalog(profile).unwrap_or_default();
        language.value_hint(statement, place, schema, &catalog)
    }

    /// The stricter one, if the switch was changed while connected. If there is
    /// no profile, nothing can run anyway.
    pub fn is_read_only(&self, id: &ProfileId) -> bool {
        let connection = lock(&self.connections).get(id).cloned();
        self.profile(id).map_or(true, |p| p.read_only)
            || connection.is_some_and(|c| c.profile.read_only)
    }

    fn language(&self, id: Option<&ProfileId>) -> Option<Arc<dyn raptor_sql::Language>> {
        let known = id.and_then(|id| lock(&self.known).get(id).cloned());
        let (engine, settings) = match &known {
            Some(known) => {
                (known.source.engine.clone(), known.catalog.snapshot().settings().clone())
            }
            None => {
                let saved = id.and_then(|id| self.profile(id).ok()).map(|p| p.engine);
                (saved.or_else(|| Some(self.engines.first()?.0.clone()))?, Default::default())
            }
        };
        Some((self.engine(&engine).ok()?.dialect)(&settings))
    }

    fn profile(&self, id: &ProfileId) -> Result<Profile, ServiceError> {
        if let Some(profile) = lock(&self.unsaved).get(id) {
            return Ok(profile.clone());
        }
        let Some(store) = &self.files else { return Err(ServiceError::NotFound) };
        let profiles = store.profiles.list().map_err(files)?;
        profiles.into_iter().find(|p| p.id == id.0).ok_or(ServiceError::NotFound)
    }

    fn result(&self, result: ResultHandle) -> Result<Arc<StoredResult>, ServiceError> {
        self.results.get(result).ok_or(ServiceError::NotFound)
    }

    fn connection(&self, id: &ProfileId) -> Result<Arc<Connection>, ServiceError> {
        lock(&self.connections).get(id).cloned().ok_or(ServiceError::NotConnected)
    }

    fn hand_over(
        &self,
        profile: &ProfileId,
        job: JobId,
        stop: Stop,
        work: Work,
    ) -> Result<Progress, ServiceError> {
        if self.connection(profile)?.push(self, Todo { job, stop, work }) {
            Ok(Progress::HandedOver)
        } else {
            Err(ServiceError::NotConnected)
        }
    }

    fn perform(
        self: &Arc<Self>,
        job: JobId,
        stop: Stop,
        request: Request,
    ) -> Result<Progress, ServiceError> {
        policy::check(&request, |run| self.circumstances(run)).map_err(ServiceError::Refused)?;
        match request.command {
            Command::File(command) => self.perform_file(job, command)?,
            Command::Cancel { job } => self.jobs.cancel(job),
            Command::Answer { job, answer } => self.answer(job, answer)?,
            Command::Suspend => {
                let connections: Vec<_> = lock(&self.connections).values().cloned().collect();
                connections.iter().for_each(|c| c.close_tunnel());
            }
            Command::ListProfiles => self.list(job)?,
            Command::SaveProfile { profile, secrets } => self.save(job, *profile, &secrets)?,
            Command::UseProfile { profile, secrets } => {
                self.engine(&profile.engine)?;
                for (kind, secret) in &secrets {
                    let _ = self.memory.set(&profile.id, *kind, &secret.0);
                }
                lock(&self.unsaved).insert(ProfileId(profile.id.clone()), *profile);
            }
            Command::DeleteProfile { profile } => return self.delete(job, profile),
            Command::TestConnection { profile, secrets } => {
                return self.test(job, stop, *profile, &secrets);
            }
            Command::ReadUri { mut profile, uri } => {
                // A URI says which kind of database it is for.
                let owner = self.engines.iter().find(|(_, k)| k.engine.owns_uri(uri.expose()));
                if let Some((name, _)) = owner
                    && *name != profile.engine
                {
                    profile.engine.clone_from(name);
                    // Belong to a server of the other kind.
                    (profile.database, profile.default_schema) = (None, None);
                }
                let engine = self.engine(&profile.engine)?.engine;
                let found = engine.read_uri(uri.expose()).map_err(|e| ServiceError::BadUri(e.0))?;
                profiles::fill_in(&mut profile, &found);
                let event = EventKind::UriRead {
                    profile,
                    password: found.password.map(Secret),
                    ignored: found.ignored,
                    notices: found.notices,
                };
                self.jobs.emit(job, event);
            }
            Command::WriteUri { profile } => {
                let engine = self.engine(&profile.engine)?.engine;
                let uri = engine.write_uri(&profiles::as_uri(&profile));
                self.jobs.emit(job, EventKind::UriWritten(uri.ok_or(ServiceError::NotFound)?));
            }
            Command::ListSshHosts => {
                let SshFiles { config, home, .. } = &self.ssh_files;
                let config = SshConfig::read(config, home).map_err(|_| {
                    ServiceError::Files("The SSH config file cannot be read.".into())
                })?;
                self.jobs.emit(job, EventKind::SshHosts(config.hosts()));
            }
            Command::Connect { profile } => return self.connect(job, stop, profile),
            Command::Disconnect { profile } => return Ok(self.disconnect(job, profile)),
            Command::Refresh { profile, step, scope } => {
                let work = match (step, scope) {
                    (IntrospectStep::Source, scope) => Work::Part(step, scope),
                    (_, IntrospectScope::AllSchemas) => Work::Everything,
                    (_, IntrospectScope::Schema(schema)) => Work::Schemas(vec![schema]),
                    (_, scope) => Work::Part(IntrospectStep::Structure, scope),
                };
                return self.hand_over(&profile, job, stop, work);
            }
            Command::UseSchema { profile, schema } => {
                self.connection(&profile)?.move_to_front(&schema);
            }
            Command::WindowFocused { profile, schema } => {
                let connection = lock(&self.connections).get(&profile).cloned();
                if connection.is_some_and(|c| c.is_due(&schema, self.timing.focus)) {
                    return self.hand_over(&profile, job, stop, Work::Schemas(vec![schema]));
                }
            }
            Command::Accept { profile, label } => self.accept(profile, label)?,
            Command::Describe { profile, schema, object } => {
                let catalog = self.catalog(&profile).ok_or(ServiceError::NotFound)?;
                let found = catalog.schema(&schema).and_then(|s| s.object(&object));
                let def = found.ok_or(ServiceError::NotFound)?.def();
                self.jobs.emit(job, EventKind::Described(Box::new(def)));
            }
            Command::Define { profile, current_schema, text, cursor } => {
                let catalog = profile.as_ref().and_then(|p| self.catalog(p)).unwrap_or_default();
                let language = self.language(profile.as_ref()).ok_or(ServiceError::NotFound)?;
                let found = language.define(&text, cursor, current_schema.as_deref(), &catalog);
                self.jobs.emit(job, EventKind::Defined(found.map(Box::new)));
            }
            Command::Inspect { profile, current_schema, text, document_version } => {
                let known = profile.as_ref().and_then(|p| lock(&self.known).get(p).cloned());
                let catalog = known.map(|k| k.catalog.snapshot()).unwrap_or_default();
                let language = self.language(profile.as_ref()).ok_or(ServiceError::NotFound)?;
                let inspection = Inspection {
                    document_version,
                    tokens: language.tokens(&text),
                    statements: language.split(&text),
                    diagnostics: language.diagnose(&text, current_schema.as_deref(), &catalog),
                };
                self.jobs.emit(job, EventKind::Inspected(Box::new(inspection)));
            }
            Command::Complete {
                profile,
                current_schema,
                text,
                cursor,
                document_version,
                trigger,
            } => {
                // Without a schema there are still keywords and functions.
                let known = profile.as_ref().and_then(|p| lock(&self.known).get(p).cloned());
                let catalog = known.as_ref().map(|k| k.catalog.snapshot()).unwrap_or_default();
                let engine = match &known {
                    Some(known) => Some(known.source.engine.clone()),
                    None => profile.as_ref().and_then(|p| self.profile(p).ok()).map(|p| p.engine),
                };
                let language = match known {
                    Some(known) => (self.engine(&known.source.engine)?.dialect)(catalog.settings()),
                    None => self.language(profile.as_ref()).ok_or(ServiceError::NotFound)?,
                };
                let recent = profile.and_then(|p| lock(&self.recent).get(&p).cloned());
                let favorites = self.known_favorites();
                let favorites: Vec<_> = favorites
                    .iter()
                    // A tab without a connection may still get one of any kind.
                    .filter(|f| f.engine.is_none() || engine.is_none() || f.engine == engine)
                    .map(|f| NamedQuery { alias: &f.alias, name: &f.name, text: &f.statement })
                    .collect();
                let request = CompletionRequest {
                    text: &text,
                    cursor,
                    document_version,
                    catalog_version: catalog.version(),
                    server_version: catalog.settings().version,
                    current_schema: current_schema.as_deref(),
                    recent: &recent.unwrap_or_default(),
                    favorites: &favorites,
                    trigger,
                    cancelled: &|| stop.is_set(),
                };
                let list = language.complete(&request, &catalog);
                if stop.is_set() {
                    return Err(ServiceError::Cancelled);
                }
                self.jobs.emit(job, EventKind::Completed(list));
            }
            Command::Run { tab, profile, current_schema, text, part, values, approved } => {
                let (limits, purpose) = (request.limits, Purpose::Run);
                let run = Run {
                    tab,
                    profile,
                    current_schema,
                    text,
                    part,
                    values,
                    approved,
                    limits,
                    purpose,
                    follow: None,
                };
                return self.run(job, stop, run);
            }
            Command::Explain {
                tab,
                profile,
                current_schema,
                text,
                part,
                values,
                measured,
                approved,
            } => {
                let limits = request.limits;
                let purpose = if measured { Purpose::Measure } else { Purpose::Explain };
                let run = Run {
                    tab,
                    profile,
                    current_schema,
                    text,
                    part,
                    values,
                    approved,
                    limits,
                    purpose,
                    follow: None,
                };
                return self.run(job, stop, run);
            }
            Command::FollowKey { result, row, column, way, key } => {
                let result = self.result(result)?;
                let (tab, profile) = (result.made.tab, result.made.profile.clone());
                let run = Run {
                    tab,
                    profile,
                    // Its text names the schema, so the session stays where it is.
                    current_schema: None,
                    text: String::new(),
                    part: RunPart::All,
                    values: Vec::new(),
                    approved: Vec::new(),
                    limits: request.limits,
                    purpose: Purpose::Run,
                    follow: Some(Follow { result, row, column, way, key }),
                };
                return self.run(job, stop, run);
            }
            Command::CloseSession { tab } => {
                let closing = self.close_session(tab);
                self.supervise(job, async move {
                    closing.await;
                    Ok(())
                });
                return Ok(Progress::HandedOver);
            }
            Command::ListHistory => {
                let store = self.files.as_ref().map(|store| store.history.latest(MOST_HISTORY));
                let runs = store.transpose().map_err(files)?.unwrap_or_default();
                self.jobs.emit(job, EventKind::History(runs));
            }
            Command::ClearHistory => {
                if let Some(store) = &self.files {
                    store.history.clear().map_err(files)?;
                }
            }
            Command::ListFavorites => self.list_favorites(job)?,
            Command::SaveFavorite { favorite } => self.save_favorite(job, *favorite)?,
            Command::DeleteFavorite { id } => self.delete_favorite(job, &id)?,
            Command::FetchRows { result, start, count } => {
                let stored = self.result(result)?;
                let end = start.saturating_add(count.min(MOST_ROWS));
                let rows = stored.rows(start..end);
                self.jobs.emit(job, EventKind::Rows { result, start, rows });
            }
            Command::CloseResult { result, unless_pinned } => {
                let stays = |stored: Arc<StoredResult>| unless_pinned && stored.is_pinned();
                if !self.results.get(result).is_some_and(stays) {
                    self.results.close(result);
                }
            }
            // Done when it was sent.
            Command::PinResult { result, .. } => drop(self.result(result)?),
            // What they want was noted when they were sent.
            Command::SortResult { result, .. } | Command::FilterResult { result, .. } => {
                let stored = self.result(result)?;
                let view = stored.arrange(job, &stop)?;
                let (number, rows) = (view.number(), view.len(&stored));
                self.jobs.emit(job, EventKind::Arranged { result, view: number, rows });
            }
            Command::SearchResult { result, .. } => {
                let Tally { cells, rows } = self.result(result)?.look(job, &stop)?;
                self.jobs.emit(job, EventKind::Searched { result, cells, rows });
            }
            Command::CopyResult { result, selection, format, names } => {
                let stored = self.result(result)?;
                let selection = selection.unwrap_or_else(|| Selection::all(&stored));
                let mut text = Vec::new();
                Writer::new(&stored, selection)?
                    .write(format, names, &mut text, &|| stop.is_set())
                    .map_err(|_| ServiceError::Cancelled)?;
                // The writer writes only text.
                let text = String::from_utf8_lossy(&text).into_owned();
                self.jobs.emit(job, EventKind::Copied(text));
            }
            Command::ExportResult { result, path, view, format, names } => {
                let stored = self.result(result)?;
                let all = Selection { view, ..Selection::all(&stored) };
                let writer = Writer::new(&stored, all)?;
                let complete = stored.is_complete();
                let stopped = || stop.is_set();
                let rows = results::export(&writer, format, names, &path, &stopped);
                let rows = rows.map_err(|error| match error.kind() {
                    std::io::ErrorKind::Interrupted => ServiceError::Cancelled,
                    _ => ServiceError::Files(format!("The file cannot be written: {error}.")),
                })?;
                self.jobs
                    .emit(job, EventKind::Exported { rows, hidden: writer.hidden(), complete });
            }
        }
        Ok(Progress::Done)
    }

    fn list(&self, job: JobId) -> Result<(), ServiceError> {
        let profiles = match &self.files {
            Some(store) => store.profiles.list().map_err(files)?,
            None => lock(&self.unsaved).values().cloned().collect(),
        };
        self.jobs.emit(job, EventKind::Profiles(profiles));
        Ok(())
    }

    fn save(
        &self,
        job: JobId,
        profile: Profile,
        secrets: &[(SecretKind, Secret)],
    ) -> Result<(), ServiceError> {
        self.engine(&profile.engine)?;
        let (id, source) = (profile.id.clone(), CatalogSource::of(&profile));
        match &self.files {
            Some(store) => {
                let keep_cache = profile.cache_schema;
                store.profiles.save(profile).map_err(files)?;
                lock(&self.unsaved).remove(&ProfileId(id.clone()));
                if !keep_cache {
                    let _writing = lock(&store.cache_writer);
                    store.cache.delete(&id).map_err(files)?;
                }
            }
            None => {
                lock(&self.unsaved).insert(ProfileId(id.clone()), profile);
            }
        }
        self.forget_other_source(job, &ProfileId(id.clone()), source);
        let mut refused = false;
        for (kind, secret) in secrets {
            // An older one must not win over the new one.
            let _ = self.memory.delete(&id, *kind);
            if self.secrets.set(&id, *kind, &secret.0).is_err() {
                let _ = self.memory.set(&id, *kind, &secret.0);
                refused = true;
            }
        }
        if refused {
            self.jobs.emit(job, EventKind::SecretsNotSaved);
        }
        self.list(job)
    }

    /// Drops the known schema if a changed profile reads it elsewhere now. An open
    /// connection goes on with the old settings, so it keeps its schema.
    fn forget_other_source(&self, job: JobId, id: &ProfileId, source: CatalogSource) {
        if lock(&self.connections).get(id).is_some_and(|c| c.is_open()) {
            return;
        }
        match lock(&self.known).get_mut(id) {
            Some(known) if known.source != source => {
                *known = Known::new(source, CatalogSnapshot::default(), None);
            }
            _ => return,
        }
        self.announce(job, id);
    }

    fn delete(self: &Arc<Self>, job: JobId, id: ProfileId) -> Result<Progress, ServiceError> {
        // The secrets first: once the profile is gone, nobody could find them.
        for kind in SecretKind::ALL {
            let _ = self.memory.delete(&id.0, kind);
            self.secrets.delete(&id.0, kind).map_err(|e| ServiceError::Files(e.to_string()))?;
        }
        lock(&self.unsaved).remove(&id);
        if let Some(store) = &self.files {
            store.profiles.delete(&id.0).map_err(files)?;
        }
        let connection = lock(&self.connections).remove(&id);
        let core = self.clone();
        self.supervise(job, async move {
            core.close_sessions_of(&id).await;
            if let Some(connection) = connection {
                connection.close(&core).await;
                core.jobs.emit(job, EventKind::Disconnected { profile: id.clone() });
            }
            lock(&core.known).remove(&id);
            lock(&core.recent).remove(&id);
            // After the last session, which may have written the cache.
            let inner = core.clone();
            let work = move || -> Result<(), ServiceError> {
                if let Some(store) = &inner.files {
                    let _writing = lock(&store.cache_writer);
                    store.cache.delete(&id.0).map_err(files)?;
                    store.recent.delete(&id.0).map_err(files)?;
                }
                inner.list(job)
            };
            core.storage.wait(work).await?
        });
        Ok(Progress::HandedOver)
    }

    /// Runs async work and ends the job with it, also if it panics.
    fn supervise(
        self: &Arc<Self>,
        job: JobId,
        work: impl Future<Output = Result<(), ServiceError>> + Send + 'static,
    ) {
        let (core, work) = (self.clone(), spawn(work));
        spawn(async move {
            let result = work.await.unwrap_or_else(|_| Err(panicked()));
            core.jobs.end(job, result.map(|()| None));
        });
    }

    fn test(
        self: &Arc<Self>,
        job: JobId,
        stop: Stop,
        profile: Profile,
        secrets: &[(SecretKind, Secret)],
    ) -> Result<Progress, ServiceError> {
        let kind = self.engine(&profile.engine)?;
        let given = MemorySecrets::default();
        for (kind, secret) in secrets {
            let _ = given.set(&profile.id, *kind, &secret.0);
        }
        let connection = Connection::trial(profile, kind, given);
        let core = self.clone();
        self.supervise(job, async move {
            let session = core.open(&connection, &connection.profile, job, &stop).await?;
            let server = session.server().clone();
            session.close().await;
            let event = EventKind::Tested {
                server_version: server.version_text,
                encrypted: server.encrypted,
            };
            core.jobs.emit(job, event);
            Ok(())
        });
        Ok(Progress::HandedOver)
    }

    fn connect(
        self: &Arc<Self>,
        job: JobId,
        stop: Stop,
        id: ProfileId,
    ) -> Result<Progress, ServiceError> {
        let connection = self.connection_for(job, &id)?;
        if connection.push(self, Todo { job, stop, work: Work::Connect }) {
            Ok(Progress::HandedOver)
        } else {
            Err(ServiceError::NotConnected)
        }
    }

    /// The connection that a profile uses, or a new one. Logs in nowhere.
    pub fn connection_for(
        self: &Arc<Self>,
        job: JobId,
        id: &ProfileId,
    ) -> Result<Arc<Connection>, ServiceError> {
        let profile = self.profile(id)?;
        let kind = self.engine(&profile.engine)?;
        // Changed settings count from the next time there is no session.
        let used = lock(&self.connections).get(id).filter(|c| c.is_open()).cloned();
        self.load_saved(job, id, used.as_ref().map_or(&profile, |c| &c.profile));
        let mut connections = lock(&self.connections);
        let old = connections.get(id).filter(|c| c.profile == profile || c.is_open()).cloned();
        let connection = old.unwrap_or_else(|| {
            let new = Arc::new(Connection::new(id.clone(), profile, kind));
            new.start(self);
            if let Some(old) = connections.insert(id.clone(), new.clone()) {
                old.abort.set();
            }
            new
        });
        Ok(connection)
    }

    /// Uses the schema and names from the last time, until the server answers.
    fn load_saved(&self, job: JobId, id: &ProfileId, profile: &Profile) {
        let store = self.files.as_ref().filter(|_| !lock(&self.unsaved).contains_key(id));
        if !lock(&self.recent).contains_key(id) {
            let names = store.map(|s| s.recent.load(&id.0)).unwrap_or_default();
            lock(&self.recent).entry(id.clone()).or_insert(names);
        }
        let source = CatalogSource::of(profile);
        let current = lock(&self.known).get(id).is_some_and(|k| k.source == source);
        if current {
            return;
        }
        let cached = store.filter(|_| profile.cache_schema).and_then(|s| s.cache.load(&id.0));
        let cached = cached.filter(|cached| cached.source == source);
        let found = cached.is_some();
        let known = match cached {
            Some(cached) => Known::new(source, cached.catalog, Some(cached.refreshed)),
            None => Known::new(source, CatalogSnapshot::default(), None),
        };
        lock(&self.known).insert(id.clone(), known);
        if found {
            self.announce(job, id);
        }
    }

    /// Reads the structure of schemas on the session that is there for this, and
    /// waits for it.
    pub async fn read_structure(
        self: &Arc<Self>,
        job: JobId,
        profile: &ProfileId,
        schemas: Vec<String>,
        stop: &Stop,
    ) -> Result<(), ServiceError> {
        let connection = self.connection_for(job, profile)?;
        // Before it begins, so that its end cannot be missed.
        let events = self.jobs.listen();
        let (reading, reading_stop) = self.jobs.start();
        let work = Work::Schemas(schemas);
        if !connection.push(self, Todo { job: reading, stop: reading_stop.clone(), work }) {
            self.jobs.end(reading, Err(ServiceError::NotConnected));
        }
        let ended = async {
            while let Some(event) = events.next().await {
                match event.kind {
                    EventKind::Finished { .. } if event.job == reading => return Ok(()),
                    EventKind::Failed(error) if event.job == reading => return Err(error),
                    _ => {}
                }
            }
            Err(ServiceError::Cancelled)
        };
        let ended = stop.or(ended).await;
        reading_stop.set();
        ended?
    }

    fn disconnect(self: &Arc<Self>, job: JobId, id: ProfileId) -> Progress {
        let Some(connection) = lock(&self.connections).remove(&id) else { return Progress::Done };
        let core = self.clone();
        self.supervise(job, async move {
            // First, because the tunnel closes with the connection.
            core.close_sessions_of(&id).await;
            connection.close(&core).await;
            core.jobs.emit(job, EventKind::Disconnected { profile: id });
            Ok(())
        });
        Progress::HandedOver
    }

    fn accept(&self, id: ProfileId, label: String) -> Result<(), ServiceError> {
        let names = {
            let mut recent = lock(&self.recent);
            let names = recent.entry(id.clone()).or_default();
            RecentStore::add(names, label);
            names.clone()
        };
        match &self.files {
            Some(store) if !lock(&self.unsaved).contains_key(&id) => {
                store.recent.save(&id.0, &names).map_err(files)
            }
            _ => Ok(()),
        }
    }

    /// Refreshes what a statement has changed, as a job of its own.
    pub fn refresh_changed(
        self: &Arc<Self>,
        profile: &ProfileId,
        current: Option<String>,
        statement: &str,
    ) {
        if !lock(&self.connections).get(profile).is_some_and(|c| c.is_loading()) {
            return;
        }
        let (job, stop) = self.jobs.start();
        self.jobs.run(job, || self.after_ddl(job, stop, profile, current, statement));
    }

    /// Refreshes the current schema and every schema that the statement names.
    /// That covers whatever it changed, without parsing it.
    fn after_ddl(
        &self,
        job: JobId,
        stop: Stop,
        profile: &ProfileId,
        current: Option<String>,
        statement: &str,
    ) -> Result<Progress, ServiceError> {
        let mut names: Vec<String> = current.into_iter().collect();
        if let Some(language) = self.language(Some(profile)) {
            for token in language.tokens(statement) {
                let text = statement.get(token.span.start..token.span.end).unwrap_or_default();
                match token.kind {
                    TokenKind::Word => names.push(language.unquoted_name(text)),
                    TokenKind::QuotedName => {
                        // The first letter is the quote, whichever it is.
                        let mut letters = text.chars();
                        let quote = letters.next().unwrap_or('`');
                        let inner = letters.as_str().trim_end_matches(quote);
                        names.push(inner.replace(&format!("{quote}{quote}"), &quote.to_string()));
                    }
                    _ => {}
                }
            }
        }
        self.hand_over(profile, job, stop, Work::Schemas(names))
    }
}
