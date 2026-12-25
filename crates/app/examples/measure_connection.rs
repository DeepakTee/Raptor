//! Connects to the large schema, then again from the cache, and shows times and
//! the memory that macOS counts for this process.
//!
//!     testlab/lab.sh up && testlab/lab.sh load-large mysql84
//!     cargo run --release -p raptor-app --features db-tests --example measure_connection
#![allow(dead_code)]

#[path = "../../../testlab/lab.rs"]
mod lab;

use std::{process::Command as Process, thread, time::Duration, time::Instant};

use raptor_app::*;

fn footprint() -> String {
    let id = std::process::id().to_string();
    let output = Process::new("/usr/bin/footprint").arg(&id).output().expect("macOS has it");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let line = text.lines().find(|l| l.contains("Footprint:")).unwrap_or("unknown");
    line.split("Footprint:").last().unwrap_or(line).trim().to_owned()
}

fn main() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut profile = Profile::new("Lab", "mysql", "127.0.0.1", lab::port("MYSQL84"));
    profile.user = lab::ROOT.0.into();
    profile.tls.ca_file = Some(lab::authority());
    for round in ["first time", "from the cache", "from the cache"] {
        let folders = Folders::inside(folder.path()).expect("folders");
        let service = LocalService::new(Setup { folders: Some(folders), ..Setup::default() });
        let events = service.events();
        let submit = |command| {
            service.submit(Request { actor: Actor::Cli, command, limits: Limits::default() })
        };
        submit(Command::SaveProfile {
            profile: Box::new(profile.clone()),
            secrets: vec![(SecretKind::DatabasePassword, lab::ROOT.1.into())],
        });
        let start = Instant::now();
        let job = submit(Command::Connect { profile: ProfileId(profile.id.clone()) });
        let mut usable = None;
        while let Some(event) = events.next_blocking() {
            match event.kind {
                _ if event.job != job => {}
                EventKind::CatalogChanged { .. } => {
                    usable.get_or_insert(start.elapsed());
                }
                EventKind::Finished { .. } => break,
                EventKind::Failed(error) => panic!("{error}"),
                _ => {}
            }
        }
        let all = start.elapsed();
        thread::sleep(Duration::from_secs(2));
        println!(
            "{round}: names after {:.0?}, everything after {all:.0?}, idle memory {}",
            usable.unwrap_or_default(),
            footprint()
        );
        submit(Command::Disconnect { profile: ProfileId(profile.id.clone()) });
        thread::sleep(Duration::from_millis(500));
    }
}
