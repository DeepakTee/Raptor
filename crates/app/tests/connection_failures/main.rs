//! Attacks the connection layer through the service, as a front end sees it
//! (M2-8). Needs the lab: scripts/db-tests.sh

#![allow(dead_code)]

#[path = "../../../../testlab/lab.rs"]
mod lab;

mod drops;
mod explain;
mod keys;
mod privacy;
mod proxy;
mod refusals;
mod running;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use raptor_app::*;
use raptor_db::ssh::SshFiles;
use tempfile::TempDir;

const VERSIONS: [&str; 3] = ["MYSQL80", "MYSQL84", "MYSQL97"];

/// Tests that change the shared SSH server take this, and those they would break.
static SSH: Mutex<()> = Mutex::new(());

fn ssh_server() -> MutexGuard<'static, ()> {
    SSH.lock().unwrap_or_else(|e| e.into_inner())
}

/// A service with a home of its own, and a user who types prepared answers.
struct App {
    service: LocalService,
    events: EventStream,
    home: Arc<TempDir>,
    /// Trust unknown SSH servers.
    trusting: bool,
    passwords: Vec<(SecretKind, String)>,
}

fn app() -> App {
    app_in(Arc::new(tempfile::tempdir().unwrap()))
}

/// Like starting the app again, if the home was used before.
fn app_in(home: Arc<TempDir>) -> App {
    let ssh = home.path().join(".ssh");
    let service = LocalService::new(Setup {
        folders: Some(Folders::inside(home.path()).unwrap()),
        ssh_files: SshFiles {
            known_hosts: vec![ssh.join("known_hosts")],
            config: ssh.join("config"),
            agent: None,
            home: home.path().into(),
        },
        ..Setup::default()
    });
    let password = (SecretKind::DatabasePassword, lab::APP.1.to_owned());
    App { events: service.events(), service, home, trusting: true, passwords: vec![password] }
}

fn direct(host: &str, port: u16) -> Profile {
    let mut profile = Profile::new("Lab", "mysql", host, port);
    profile.user = lab::APP.0.into();
    profile.tls.ca_file = Some(lab::authority());
    profile
}

fn through_ssh(host: &str) -> Profile {
    let mut profile = direct(host, 3306);
    profile.ssh = Some(SshProfile {
        host: "127.0.0.1".into(),
        port: lab::port("SSH"),
        user: lab::SSH_USER.into(),
        login: SshLogin::KeyFile(lab::ssh_file("client_plain")),
        jump: None,
        unknown: Default::default(),
    });
    profile
}

fn id(profile: &Profile) -> ProfileId {
    ProfileId(profile.id.clone())
}

impl App {
    fn send(&self, command: Command) -> JobId {
        self.service.submit(Request { actor: Actor::User, command, limits: Limits::default() })
    }

    /// Every event of a job. Answers its questions, and fails if it hangs.
    fn wait(&self, job: JobId) -> Vec<EventKind> {
        let mut found = Vec::new();
        let limit = Instant::now() + Duration::from_secs(60);
        while !matches!(found.last(), Some(EventKind::Finished { .. } | EventKind::Failed(_))) {
            let left = limit.saturating_duration_since(Instant::now());
            let next = raptor_db::block_on(raptor_db::timeout(left, self.events.next()));
            let event = next.expect("the job hangs").expect("the service runs");
            if event.job != job {
                continue;
            }
            if let EventKind::Asked(question) = &event.kind {
                self.send(Command::Answer { job, answer: self.answer(question) });
            }
            found.push(event.kind);
        }
        found
    }

    fn answer(&self, question: &Question) -> Answer {
        match question {
            Question::HostKey { .. } if self.trusting => Answer::TrustHost,
            Question::HostKey { .. } => Answer::Refuse,
            Question::ResultsFull { .. } => Answer::Refuse,
            Question::Secret(kind) => {
                let typed = self.passwords.iter().find(|(k, _)| k == kind);
                let secret = typed.map(|(_, text)| text.as_str()).unwrap_or_default().into();
                Answer::Secret { secret, remember: true }
            }
        }
    }

    fn run(&self, command: Command) -> Vec<EventKind> {
        self.wait(self.send(command))
    }

    fn ok(&self, command: Command) -> Vec<EventKind> {
        let found = self.run(command);
        if let Some(EventKind::Failed(error)) = found.last() {
            panic!("{error}");
        }
        found
    }

    fn save(&self, profile: &Profile) {
        self.ok(Command::SaveProfile { profile: Box::new(profile.clone()), secrets: vec![] });
    }

    fn connect(&self, profile: &Profile) -> Vec<EventKind> {
        self.save(profile);
        self.run(Command::Connect { profile: id(profile) })
    }

    fn refresh(&self, profile: &Profile, scope: IntrospectScope) -> Vec<EventKind> {
        let step = IntrospectStep::Structure;
        self.run(Command::Refresh { profile: id(profile), step, scope })
    }

    fn has(&self, profile: &Profile, schema: &str, table: &str) -> bool {
        let catalog = self.service.catalog(&id(profile));
        catalog.is_some_and(|c| c.schema(schema).is_some_and(|s| s.relation(table).is_some()))
    }

    fn known_hosts(&self) -> PathBuf {
        self.home.path().join(".ssh/known_hosts")
    }
}

/// The error that ended a job.
fn failure(events: &[EventKind]) -> &DbError {
    match events.last() {
        Some(EventKind::Failed(ServiceError::Database(error))) => error,
        other => panic!("expected a failed connection, not {other:?}"),
    }
}

fn finished(events: &[EventKind]) -> bool {
    matches!(events.last(), Some(EventKind::Finished { .. }))
}

fn asked(events: &[EventKind]) -> bool {
    events.iter().any(|e| matches!(e, EventKind::Asked(Question::HostKey { .. })))
}

/// Whether the last word on the catalog was that it is out of date.
fn stale(events: &[EventKind]) -> bool {
    let last = events.iter().rev().find_map(|e| match e {
        EventKind::CatalogChanged { stale, .. } => Some(*stale),
        _ => None,
    });
    last.unwrap_or(false)
}
