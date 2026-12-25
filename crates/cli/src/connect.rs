//! Connecting to a server, and asking the person at the terminal.

use std::{
    fs::File,
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
};

use raptor_app::{
    Actor, Answer, Command, EventKind, Folders, Limits, LocalService, Profile, ProfileId, Question,
    Request, SecretKind, Service, ServiceError, Setup,
};
use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};

use crate::Problem;

/// The user's own service, or one that keeps its files in a folder.
pub fn service(folder: Option<String>) -> Result<LocalService, Problem> {
    let setup = match folder {
        None => Setup::of_user(),
        Some(path) => Folders::inside(Path::new(&path))
            .map(|folders| Setup { folders: Some(folders), ..Setup::default() }),
    };
    let setup = setup.map_err(|e| Problem::Failed(format!("The app's folders: {}.", e.kind())))?;
    Ok(LocalService::new(setup))
}

/// Does one command to its end, and answers questions by asking the user.
pub fn perform(
    service: &dyn Service,
    command: Command,
    seen: impl FnMut(EventKind),
) -> Result<(), Problem> {
    match attempt(service, command, Limits::default(), seen)? {
        Ok(()) => Ok(()),
        Err(error) => Err(Problem::Failed(error.to_string())),
    }
}

/// The same, with limits, and with the service's own error for the caller.
pub fn attempt(
    service: &dyn Service,
    command: Command,
    limits: Limits,
    mut seen: impl FnMut(EventKind),
) -> Result<Result<(), ServiceError>, Problem> {
    let submit = |command| service.submit(Request { actor: Actor::Cli, command, limits });
    let events = service.events();
    let job = submit(command);
    while let Some(event) = events.next_blocking() {
        if event.job != job {
            continue;
        }
        match event.kind {
            EventKind::Finished { .. } => return Ok(Ok(())),
            EventKind::Failed(error) => return Ok(Err(error)),
            EventKind::Asked(question) => {
                let answer = ask(&question).map_err(|_| {
                    Problem::Failed("There is nobody to answer the question.".into())
                })?;
                submit(Command::Answer { job, answer });
            }
            other => seen(other),
        }
    }
    Err(Problem::Failed("The service stopped.".into()))
}

fn ask(question: &Question) -> io::Result<Answer> {
    match question {
        Question::HostKey { message, fingerprint } => {
            eprintln!("{message}\nThe fingerprint of its key is {fingerprint}.");
            eprint!("Trust it from now on? Type `yes` to accept: ");
            let agrees = read_line()?.trim() == "yes";
            Ok(if agrees { Answer::TrustHost } else { Answer::Refuse })
        }
        Question::ResultsFull { .. } => {
            eprint!("The results take a lot of memory. Type `yes` to go on: ");
            let agrees = read_line()?.trim() == "yes";
            Ok(if agrees { Answer::Continue } else { Answer::Refuse })
        }
        Question::Secret(kind) => {
            eprint!(
                "{}: ",
                match kind {
                    SecretKind::DatabasePassword => "Database password",
                    SecretKind::SshPassword => "SSH password",
                    SecretKind::KeyPassphrase => "Passphrase of the SSH key",
                }
            );
            let secret = read_hidden()?.into();
            Ok(Answer::Secret { secret, remember: false })
        }
    }
}

pub fn read_line() -> io::Result<String> {
    io::stderr().flush()?;
    let mut line = String::new();
    if io::stdin().lock().read_line(&mut line)? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    line.truncate(line.trim_end_matches(['\n', '\r']).len());
    Ok(line)
}

/// Reads a line without showing it, if there is a terminal.
fn read_hidden() -> io::Result<String> {
    if !io::stdin().is_terminal() {
        return read_line();
    }
    let terminal = File::open("/dev/tty")?;
    let shown = tcgetattr(&terminal)?;
    let mut hidden = shown.clone();
    hidden.local_modes.remove(LocalModes::ECHO);
    tcsetattr(&terminal, OptionalActions::Flush, &hidden)?;
    let line = read_line();
    tcsetattr(&terminal, OptionalActions::Now, &shown)?;
    eprintln!();
    line
}

fn profiles(service: &dyn Service) -> Result<Vec<Profile>, Problem> {
    let mut found = Vec::new();
    perform(service, Command::ListProfiles, |event| {
        if let EventKind::Profiles(profiles) = event {
            found = profiles;
        }
    })?;
    Ok(found)
}

/// Finds a saved profile by name or id.
pub fn saved(service: &dyn Service, name: &str) -> Result<Profile, Problem> {
    let mut found = profiles(service)?;
    found.retain(|p| p.name == name || p.id == name);
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(Problem::Failed(format!("There is no profile `{name}`."))),
        _ => Err(Problem::Failed(format!("Several profiles are called `{name}`. Use its id."))),
    }
}

/// Makes a profile from a URI, for this one time.
pub fn from_uri(service: &dyn Service, uri: &str) -> Result<Profile, Problem> {
    let mut found = None;
    // The URI says which kind of database it is for.
    let empty = Box::new(Profile::new("", "mysql", "", 3306));
    perform(service, Command::ReadUri { profile: empty, uri: uri.into() }, |event| {
        if let EventKind::UriRead { profile, password, ignored, notices } = event {
            for notice in notices {
                eprintln!("{notice}");
            }
            if !ignored.is_empty() {
                eprintln!("Ignored in the URI: {}.", ignored.join(", "));
            }
            found = Some((*profile, password.is_some()));
        }
    })?;
    let Some((profile, password)) = found else {
        return Err(Problem::Failed("The URI cannot be read.".into()));
    };
    // Other programs can see arguments, and the shell writes them to its history.
    if password {
        return Err(Problem::Usage("Leave the password out of the URI. It is asked for.".into()));
    }
    let command = Command::UseProfile { profile: Box::new(profile.clone()), secrets: Vec::new() };
    perform(service, command, |_| {})?;
    Ok(profile)
}

/// Connects and waits until the whole schema is loaded.
pub fn connected(
    service: LocalService,
    profile: Profile,
) -> Result<(LocalService, ProfileId, Option<String>), Problem> {
    let id = ProfileId(profile.id);
    perform(&service, Command::Connect { profile: id.clone() }, |event| {
        if let EventKind::Connected { server_version, encrypted, .. } = event {
            let how = if encrypted { "encrypted" } else { "not encrypted" };
            eprintln!("Connected to {server_version}, {how}.");
        }
    })?;
    Ok((service, id, profile.default_schema))
}

/// `raptor-cli profiles`
pub fn list(
    mut arguments: impl Iterator<Item = String>,
    folder: Option<String>,
) -> Result<(), Problem> {
    let json = match arguments.next().as_deref() {
        None => false,
        Some("--json") => true,
        Some(other) => return Err(Problem::Usage(format!("There is no option `{other}`."))),
    };
    let found = profiles(&service(folder)?)?;
    if json {
        let text = serde_json::to_string_pretty(&found);
        println!("{}", text.map_err(|e| Problem::Failed(e.to_string()))?);
        return Ok(());
    }
    for profile in found {
        let tunnel = if profile.ssh.is_some() { " through SSH" } else { "" };
        println!("{}  {}:{}{tunnel}", profile.name, profile.host, profile.port);
    }
    Ok(())
}
