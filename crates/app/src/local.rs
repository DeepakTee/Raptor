//! The service that runs inside this process.

use std::{
    io,
    sync::{Arc, Mutex},
};

use raptor_catalog::CatalogSnapshot;
use raptor_db::{
    Capabilities, IntrospectScope, IntrospectStep,
    mysql::MySqlEngine,
    spawn,
    ssh::{SshConfig, SshFiles},
};
use raptor_sql::{CompletionRequest, StatementFacts, TokenKind, mysql::MySql};
use raptor_store::{
    CacheStore, Folders, Keychain, Log, MemorySecrets, Profile, ProfileStore, RecentStore,
    ScratchStore, SecretKind, SecretStore, SessionStore, SettingsStore, StoreError,
};

use crate::{
    Command, EventKind, EventStream, Inspection, JobId, PRODUCT_NAME, ProfileId, Request, Secret,
    Service, ServiceError, Timing,
    connection::{Connection, Todo, Work},
    core::{Core, EngineKind, Files, Known},
    jobs::{Progress, Stop, lock, panicked},
    policy::{self, Circumstances},
    pool::Pool,
    profiles,
};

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
        Self {
            engines: vec![("mysql".into(), mysql)],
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
}

impl LocalService {
    /// Starts the service and its threads.
    pub fn new(setup: Setup) -> Self {
        let default = setup.engines.first().map(|(name, _)| name.clone()).unwrap_or_default();
        let known = setup.catalogs.into_iter();
        let known = known.map(|(id, catalog)| (id, Known::new(&default, catalog, None)));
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
        let default = self.core.engines.first().map(|(name, _)| name.clone()).unwrap_or_default();
        lock(&self.core.known)
            .entry(profile.clone())
            .or_insert_with(|| Known::new(&default, CatalogSnapshot::default(), None));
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

    /// Refreshes what a statement may have changed, after it has succeeded.
    /// Running statements calls this for every one that is
    /// [`Ddl`](raptor_sql::StatementKind::Ddl).
    pub fn refresh_after_ddl(
        &self,
        profile: &ProfileId,
        current_schema: Option<&str>,
        statement: &str,
    ) -> JobId {
        let (job, stop) = self.core.jobs.start();
        let (core, profile) = (self.core.clone(), profile.clone());
        let (current, statement) = (current_schema.map(String::from), statement.to_owned());
        self.commands.spawn(move || {
            core.jobs.run(job, || core.after_ddl(job, stop, &profile, current, &statement));
        });
        job
    }
}

impl Drop for LocalService {
    fn drop(&mut self) {
        // The loaders hold the core, so they must end for the streams to end.
        self.core.jobs.cancel_all();
        for (_, connection) in lock(&self.core.connections).drain() {
            connection.abort.set();
        }
    }
}

impl Service for LocalService {
    fn submit(&self, request: Request) -> JobId {
        let (job, stop) = self.core.jobs.start();
        let core = self.core.clone();
        let quick = matches!(
            request.command,
            Command::Complete { .. } | Command::Describe { .. } | Command::Inspect { .. }
        );
        if let Command::Complete { .. } = request.command {
            let older = lock(&core.completing).insert(request.actor, stop.clone());
            if let Some(older) = older {
                older.set();
            }
        }
        // At once, because what these are for may keep the threads busy.
        if let Command::Cancel { .. } | Command::Answer { .. } | Command::Suspend = request.command
        {
            self.core.jobs.run(job, || core.perform(job, stop, request));
            return job;
        }
        let pool = match request.command {
            Command::File(_) => &self.files,
            _ if quick => &self.completion,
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
    /// What the gate asks about a statement.
    fn circumstances(&self, id: &ProfileId, text: &str) -> Circumstances {
        let saved = self.profile(id).ok();
        let connection = lock(&self.connections).get(id).cloned();
        let language = self.language(Some(id));
        // The stricter one, if the switch was changed while connected. If there
        // is no profile, nothing can run anyway.
        let read_only = saved.as_ref().is_none_or(|p| p.read_only)
            || connection.is_some_and(|c| c.profile.read_only);
        let facts = language.map_or_else(StatementFacts::default, |l| l.inspect(text));
        Circumstances { read_only, facts }
    }

    fn language(&self, id: Option<&ProfileId>) -> Option<Arc<dyn raptor_sql::Language>> {
        let known = id.and_then(|id| lock(&self.known).get(id).cloned());
        let (engine, settings) = match &known {
            Some(known) => (known.engine.clone(), known.catalog.snapshot().settings().clone()),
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
        policy::check(&request, |profile, text| self.circumstances(profile, text))
            .map_err(ServiceError::Refused)?;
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
                let engine = known.map(|k| k.engine);
                let engine = engine.or_else(|| self.engines.first().map(|(n, _)| n.clone()));
                let language =
                    (self.engine(&engine.unwrap_or_default())?.dialect)(catalog.settings());
                let recent = profile.and_then(|p| lock(&self.recent).get(&p).cloned());
                let request = CompletionRequest {
                    text: &text,
                    cursor,
                    document_version,
                    catalog_version: catalog.version(),
                    server_version: catalog.settings().version,
                    current_schema: current_schema.as_deref(),
                    recent: &recent.unwrap_or_default(),
                    trigger,
                    cancelled: &|| stop.is_set(),
                };
                let list = language.complete(&request, &catalog);
                if stop.is_set() {
                    return Err(ServiceError::Cancelled);
                }
                self.jobs.emit(job, EventKind::Completed(list));
            }
            Command::RunStatement { .. }
            | Command::FetchRows { .. }
            | Command::CloseResult { .. } => {
                return Err(ServiceError::Internal("This command is not built yet.".into()));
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
        let id = profile.id.clone();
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
        let profile = self.profile(&id)?;
        let kind = self.engine(&profile.engine)?;
        self.load_saved(job, &id, &profile);
        let mut connections = lock(&self.connections);
        // Changed settings count from the next time there is no session.
        let old = connections.get(&id).filter(|c| c.profile == profile || c.is_open()).cloned();
        let connection = old.unwrap_or_else(|| {
            let new = Arc::new(Connection::new(id.clone(), profile, kind));
            new.start(self);
            if let Some(old) = connections.insert(id.clone(), new.clone()) {
                old.abort.set();
            }
            new
        });
        drop(connections);
        if connection.push(self, Todo { job, stop, work: Work::Connect }) {
            Ok(Progress::HandedOver)
        } else {
            Err(ServiceError::NotConnected)
        }
    }

    /// Uses the schema and names from the last time, until the server answers.
    fn load_saved(&self, job: JobId, id: &ProfileId, profile: &Profile) {
        let store = self.files.as_ref().filter(|_| !lock(&self.unsaved).contains_key(id));
        if !lock(&self.recent).contains_key(id) {
            let names = store.map(|s| s.recent.load(&id.0)).unwrap_or_default();
            lock(&self.recent).entry(id.clone()).or_insert(names);
        }
        let current = lock(&self.known).get(id).is_some_and(|k| k.engine == profile.engine);
        if current {
            return;
        }
        let cached = store.filter(|_| profile.cache_schema).and_then(|s| s.cache.load(&id.0));
        let found = cached.is_some();
        let known = match cached {
            Some(cached) => Known::new(&profile.engine, cached.catalog, Some(cached.refreshed)),
            None => Known::new(&profile.engine, CatalogSnapshot::default(), None),
        };
        lock(&self.known).insert(id.clone(), known);
        if found {
            self.announce(job, id);
        }
    }

    fn disconnect(self: &Arc<Self>, job: JobId, id: ProfileId) -> Progress {
        let Some(connection) = lock(&self.connections).remove(&id) else { return Progress::Done };
        let core = self.clone();
        self.supervise(job, async move {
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
                    TokenKind::Word => names.push(text.into()),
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
