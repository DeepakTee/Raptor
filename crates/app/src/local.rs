//! The service that runs inside this process.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use raptor_catalog::{Catalog, CatalogSnapshot, ServerSettings};
use raptor_sql::{CompletionRequest, Language, mysql::MySql};

use crate::{
    Actor, Command, EventKind, EventStream, JobId, ProfileId, Request, Service, ServiceError,
    jobs::{Jobs, Outcome, Stop, lock},
    policy,
    pool::Pool,
};

/// Builds the query language for one server's settings.
pub type Dialect = Arc<dyn Fn(&ServerSettings) -> Arc<dyn Language> + Send + Sync>;

/// What a service starts with.
pub struct Setup {
    /// The query language of every profile.
    pub dialect: Dialect,
    /// Schemas that are known without connecting.
    pub catalogs: Vec<(ProfileId, CatalogSnapshot)>,
}

impl Default for Setup {
    fn default() -> Self {
        Self { dialect: Arc::new(|settings| Arc::new(MySql::new(settings))), catalogs: Vec::new() }
    }
}

/// The real [`Service`]. Dropping it ends every event stream.
pub struct LocalService {
    core: Arc<Core>,
    /// Kept apart from other work, so that nothing can hold up typing.
    completion: Pool,
}

struct Core {
    jobs: Jobs,
    dialect: Dialect,
    catalogs: Mutex<HashMap<ProfileId, Arc<Catalog>>>,
    /// The completion that each kind of front end waits for (CNC-3).
    completing: Mutex<HashMap<Actor, Stop>>,
}

impl LocalService {
    /// Starts the service and its threads.
    pub fn new(setup: Setup) -> Self {
        let catalogs =
            setup.catalogs.into_iter().map(|(id, catalog)| (id, Arc::new(Catalog::new(catalog))));
        Self {
            core: Arc::new(Core {
                jobs: Jobs::default(),
                dialect: setup.dialect,
                catalogs: Mutex::new(catalogs.collect()),
                completing: Mutex::default(),
            }),
            completion: Pool::new("completion", 2),
        }
    }

    /// A profile's schema as it is now. Never waits.
    pub fn catalog(&self, profile: &ProfileId) -> Option<Arc<CatalogSnapshot>> {
        self.core.catalog(profile)
    }
}

impl Service for LocalService {
    fn submit(&self, request: Request) -> JobId {
        let (job, stop) = self.core.jobs.start();
        if let Err(refusal) = policy::check(&request) {
            self.core.jobs.end(job, Err(ServiceError::Refused(refusal)));
            return job;
        }
        // At once, because the work to stop may be what keeps the threads busy.
        if let Command::Cancel { job: other } = request.command {
            self.core.jobs.cancel(other);
            self.core.jobs.end(job, Ok(None));
            return job;
        }
        if let Command::Complete { .. } = request.command {
            let older = lock(&self.core.completing).insert(request.actor, stop.clone());
            if let Some(older) = older {
                older.set();
            }
        }
        let core = self.core.clone();
        self.completion.spawn(move || {
            core.jobs.run(job, || core.perform(job, &stop, request.command));
        });
        job
    }

    fn events(&self) -> EventStream {
        self.core.jobs.listen()
    }
}

impl Core {
    fn catalog(&self, profile: &ProfileId) -> Option<Arc<CatalogSnapshot>> {
        lock(&self.catalogs).get(profile).map(|catalog| catalog.snapshot())
    }

    fn perform(&self, job: JobId, stop: &Stop, command: Command) -> Outcome {
        match command {
            Command::Complete {
                profile,
                current_schema,
                text,
                cursor,
                document_version,
                trigger,
            } => {
                // A tab without a connection still gets keywords and functions.
                let catalog = match &profile {
                    Some(profile) => self.catalog(profile).ok_or(ServiceError::NotFound)?,
                    None => Arc::default(),
                };
                let request = CompletionRequest {
                    text: &text,
                    cursor,
                    document_version,
                    catalog_version: catalog.version(),
                    server_version: catalog.settings().version,
                    current_schema: current_schema.as_deref(),
                    recent: &[],
                    trigger,
                    cancelled: &|| stop.is_set(),
                };
                let list = (self.dialect)(catalog.settings()).complete(&request, &catalog);
                if stop.is_set() {
                    return Err(ServiceError::Cancelled);
                }
                self.jobs.emit(job, EventKind::Completed(list));
            }
            Command::Describe { profile, schema, object } => {
                let catalog = self.catalog(&profile).ok_or(ServiceError::NotFound)?;
                let found = catalog.schema(&schema).and_then(|s| s.object(&object));
                let def = found.ok_or(ServiceError::NotFound)?.def();
                self.jobs.emit(job, EventKind::Described(Box::new(def)));
            }
            // `submit` does `Cancel`. The gate lets none of the others through yet.
            _ => return Err(ServiceError::Internal("This command is not built yet.".into())),
        }
        Ok(None)
    }
}
