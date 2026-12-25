//! The service with a language that waits, answers or panics on demand.

use std::{
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use raptor_app::{
    catalog::{
        CatalogSnapshot, ObjectKind, ObjectName,
        test_support::{shop_and_billing, snapshot},
    },
    *,
};
use raptor_sql::{CompletionRequest, Language, mysql::MySql};

/// Answers with the text itself. `wait` blocks until cancelled, `boom` panics.
struct Stub(mpsc::SyncSender<()>);

impl Language for Stub {
    fn complete(&self, r: &CompletionRequest<'_>, catalog: &CatalogSnapshot) -> CompletionList {
        match r.text {
            "boom" => panic!("MARKER"),
            "wait" => {
                self.0.send(()).unwrap();
                while !(r.cancelled)() {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            _ => {}
        }
        CompletionList {
            document_version: r.document_version,
            catalog_version: catalog.version(),
            inline: Some(r.text.into()),
            ..CompletionList::default()
        }
    }

    fn diagnose(&self, _: &str, _: Option<&str>, _: &CatalogSnapshot) -> Vec<Diagnostic> {
        Vec::new()
    }

    fn tokens(&self, text: &str) -> Vec<Token> {
        MySql::default().tokens(text)
    }

    fn split(&self, text: &str) -> Vec<StatementSpan> {
        MySql::default().split(text)
    }

    fn inspect(&self, statement: &str) -> StatementFacts {
        MySql::default().inspect(statement)
    }

    fn quote_name(&self, name: &str) -> String {
        name.into()
    }

    fn quote_text(&self, text: &str) -> String {
        text.into()
    }
}

fn service() -> (LocalService, mpsc::Receiver<()>) {
    let (sender, waiting) = mpsc::sync_channel(10);
    let service = LocalService::new(Setup {
        engines: vec![(
            "stub".into(),
            EngineKind {
                engine: Arc::new(raptor_db::mysql::MySqlEngine::default()),
                dialect: Arc::new(move |_| Arc::new(Stub(sender.clone()))),
            },
        )],
        catalogs: vec![(ProfileId("shop".into()), snapshot(shop_and_billing()))],
        ..Setup::default()
    });
    (service, waiting)
}

fn submit(service: &LocalService, actor: Actor, command: Command) -> JobId {
    service.submit(Request { actor, command, limits: Limits::default() })
}

fn complete(text: &str, document_version: u64) -> Command {
    Command::Complete {
        profile: Some(ProfileId("shop".into())),
        current_schema: None,
        text: text.into(),
        cursor: 0,
        document_version,
        trigger: CompletionTrigger::Typed,
    }
}

/// Everything that happens in a job.
fn events(stream: &EventStream, job: JobId) -> Vec<EventKind> {
    let mut found = Vec::new();
    loop {
        let event = stream.next_blocking().expect("the service is running");
        if event.job != job {
            continue;
        }
        let last = matches!(event.kind, EventKind::Finished { .. } | EventKind::Failed(_));
        found.push(event.kind);
        if last {
            return found;
        }
    }
}

const CANCELLED: EventKind = EventKind::Failed(ServiceError::Cancelled);
const FINISHED: EventKind = EventKind::Finished { summary: None };

#[test]
fn a_newer_completion_replaces_the_older_one() {
    let (service, waiting) = service();
    let stream = service.events();
    let old = submit(&service, Actor::User, complete("wait", 1));
    waiting.recv().unwrap();
    // The command-line tool asks for itself only.
    submit(&service, Actor::Cli, complete("other", 1));
    let new = submit(&service, Actor::User, complete("new", 2));
    assert_eq!(events(&stream, old), [CANCELLED], "no stale list is sent");

    let stream = service.events();
    let again = submit(&service, Actor::User, complete("again", 3));
    let found = events(&stream, again);
    assert!(new < again);
    let EventKind::Completed(list) = &found[0] else { panic!("expected a list") };
    assert_eq!((list.document_version, list.inline.as_deref()), (3, Some("again")));
    assert_eq!(found[1..], [FINISHED]);
}

#[test]
fn a_job_can_be_cancelled_and_cancelling_an_ended_one_does_nothing() {
    let (service, waiting) = service();
    let stream = service.events();
    let job = submit(&service, Actor::User, complete("wait", 1));
    waiting.recv().unwrap();
    submit(&service, Actor::User, Command::Cancel { job });
    assert_eq!(events(&stream, job), [CANCELLED]);
    let late = submit(&service, Actor::User, Command::Cancel { job });
    assert_eq!(events(&stream, late), [FINISHED]);
}

#[test]
fn a_panic_ends_only_its_own_job() {
    let (service, _waiting) = service();
    let stream = service.events();
    // More often than there are threads.
    for _ in 0..5 {
        let job = submit(&service, Actor::User, complete("boom", 1));
        let found = events(&stream, job);
        let [EventKind::Failed(ServiceError::Internal(text))] = &found[..] else {
            panic!("expected one internal error, not {found:?}")
        };
        assert!(!text.contains("MARKER"));
    }
    let job = submit(&service, Actor::User, complete("fine", 1));
    assert_eq!(events(&stream, job).len(), 2);
}

#[test]
fn describe_reads_the_catalog() {
    let (service, _waiting) = service();
    let stream = service.events();
    let describe = |profile: &str, name: &str| Command::Describe {
        profile: ProfileId(profile.into()),
        schema: "shop".into(),
        object: ObjectName::new(ObjectKind::Table, name),
    };
    let job = submit(&service, Actor::Cli, describe("shop", "orders"));
    let found = events(&stream, job);
    let EventKind::Described(def) = &found[0] else { panic!("expected a definition") };
    assert_eq!(def.columns.len(), 5);
    for (profile, table) in [("shop", "nope"), ("nope", "orders")] {
        let job = submit(&service, Actor::Cli, describe(profile, table));
        assert_eq!(events(&stream, job), [EventKind::Failed(ServiceError::NotFound)]);
    }
}

#[test]
fn streams_end_with_the_service() {
    let (service, _waiting) = service();
    let stream = service.events();
    drop(service);
    assert_eq!(stream.next_blocking(), None);
}

#[test]
fn a_uri_fills_in_a_profile_and_back() {
    let service = LocalService::new(Setup::default());
    let stream = service.events();
    let mut profile = Profile::new("", "mysql", "", 3306);
    profile.color = Some("red".into());
    let uri = "jdbc:mysql://db.example.com:3307/shop?user=app&password=pw&foo=1";
    let command = Command::ReadUri { profile: Box::new(profile), uri: uri.into() };
    let found = events(&stream, submit(&service, Actor::User, command));
    let EventKind::UriRead { profile, password, ignored, .. } = &found[0] else {
        panic!("{found:?}")
    };
    assert_eq!((&*profile.host, profile.port, &*profile.user), ("db.example.com", 3307, "app"));
    assert_eq!(profile.default_schema.as_deref(), Some("shop"));
    assert_eq!(profile.color.as_deref(), Some("red"));
    assert_eq!(profile.tls.mode, TlsChoice::Verify);
    assert_eq!(password.as_ref().map(Secret::expose), Some("pw"));
    assert_eq!(ignored, &["foo"]);

    let command = Command::WriteUri { profile: profile.clone() };
    let found = events(&stream, submit(&service, Actor::User, command));
    let EventKind::UriWritten(uri) = &found[0] else { panic!("{found:?}") };
    assert_eq!(uri, "jdbc:mysql://db.example.com:3307/shop?user=app&sslMode=VERIFY_IDENTITY");

    let command = Command::ReadUri { profile: profile.clone(), uri: "nonsense".into() };
    let found = events(&stream, submit(&service, Actor::User, command));
    assert!(matches!(found[0], EventKind::Failed(ServiceError::BadUri(_))));
}

#[test]
fn a_uri_also_chooses_the_kind_of_database() {
    let service = LocalService::new(Setup::default());
    let stream = service.events();
    let mut profile = Profile::new("", "mysql", "", 3306);
    profile.default_schema = Some("old".into());
    let uri = "postgres://app@db.example.com/lab?sslmode=verify-full";
    let command = Command::ReadUri { profile: Box::new(profile), uri: uri.into() };
    let found = events(&stream, submit(&service, Actor::User, command));
    let EventKind::UriRead { profile, .. } = &found[0] else { panic!("{found:?}") };
    assert_eq!((&*profile.engine, profile.port), ("postgres", 5432));
    assert_eq!((profile.database.as_deref(), &profile.default_schema), (Some("lab"), &None));

    let command = Command::WriteUri { profile: profile.clone() };
    let found = events(&stream, submit(&service, Actor::User, command));
    let EventKind::UriWritten(uri) = &found[0] else { panic!("{found:?}") };
    assert_eq!(uri, "jdbc:postgresql://db.example.com:5432/lab?user=app&sslmode=verify-full");
}

#[test]
fn a_profile_that_moves_to_another_database_forgets_the_schema() {
    let mut profile = Profile::new("a", "mysql", "localhost", 3306);
    let id = ProfileId(profile.id.clone());
    let catalogs = vec![(id.clone(), snapshot(shop_and_billing()))];
    let service = LocalService::new(Setup { catalogs, ..Setup::default() });
    let stream = service.events();
    let save = |profile: &Profile| {
        let profile = Box::new(profile.clone());
        let job =
            submit(&service, Actor::User, Command::SaveProfile { profile, secrets: Vec::new() });
        assert!(!matches!(events(&stream, job).last(), Some(EventKind::Failed(_))));
        service.catalog(&id).unwrap().schemas().len()
    };
    profile.name = "b".into();
    assert_eq!(save(&profile), 2);
    profile.engine = "postgres".into();
    assert_eq!(save(&profile), 0);
}
