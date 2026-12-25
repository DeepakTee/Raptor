//! Logs that cannot leak (SEC-2). A line is built from texts in the source code
//! and from numbers, so there is no way to pass in a host, a name or SQL.

use std::{
    backtrace::Backtrace,
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::Folders;

/// A log starts again at this size, and one older file is kept.
const LIMIT: u64 = 1024 * 1024;

/// What a log line may say, besides the name of the event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// The job it belongs to.
    Job(u64),
    /// How long it took, in milliseconds.
    Milliseconds(u64),
    /// How many there were.
    Count(u64),
    /// The step that failed, or another fixed text from the source code.
    Stage(&'static str),
    /// The server's error number.
    Code(u32),
    /// The server's version.
    Server(u16, u16, u16),
}

/// The app's log file.
#[derive(Debug)]
pub struct Log {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

impl Log {
    /// Uses the app's logs folder. The file is made with the first line.
    pub fn new(folders: &Folders) -> Self {
        Self { path: folders.logs.join("app.log"), file: Mutex::new(None) }
    }

    /// Adds a line. A log that cannot be written is no reason to fail.
    pub fn write(&self, event: &'static str, fields: &[Field]) {
        let mut line = format!("{} {event}", seconds());
        for field in fields {
            // Writing to a `String` cannot fail.
            let _ = match field {
                Field::Job(n) => write!(line, " job={n}"),
                Field::Milliseconds(n) => write!(line, " ms={n}"),
                Field::Count(n) => write!(line, " count={n}"),
                Field::Stage(text) => write!(line, " stage={text}"),
                Field::Code(n) => write!(line, " code={n}"),
                Field::Server(a, b, c) => write!(line, " server={a}.{b}.{c}"),
            };
        }
        line.push('\n');
        let _ = self.append(line.as_bytes());
    }

    fn append(&self, line: &[u8]) -> io::Result<()> {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if fs::metadata(&self.path).is_ok_and(|m| m.len() >= LIMIT) {
            fs::rename(&self.path, self.path.with_extension("old.log"))?;
            *file = None;
        }
        if file.is_none() {
            *file = Some(open(&self.path)?);
        }
        file.as_mut().map_or(Ok(()), |f| f.write_all(line))
    }
}

fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new().append(true).create(true).mode(0o600).open(path)
}

fn seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Writes where the code panicked to `crash.log`, from now on. Leaves out the
/// panic's own text, here and on standard error, because it may quote user data.
pub fn record_crashes(folders: &Folders) {
    let path = folders.logs.join("crash.log");
    std::panic::set_hook(Box::new(move |panic| {
        let place = panic.location().map(ToString::to_string).unwrap_or_default();
        eprintln!("A background task stopped unexpectedly at {place}.");
        if fs::metadata(&path).is_ok_and(|m| m.len() >= LIMIT) {
            let _ = fs::remove_file(&path);
        }
        if let Ok(mut file) = open(&path) {
            let trace = Backtrace::force_capture();
            let version = env!("CARGO_PKG_VERSION");
            let _ = writeln!(file, "{} {version} panic at {place}\n{trace}", seconds());
        }
    }));
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn lines_hold_events_and_numbers() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::inside(root.path()).unwrap();
        let log = Log::new(&folders);
        log.write("connected", &[Field::Job(7), Field::Server(8, 4, 9), Field::Milliseconds(12)]);
        log.write("failed", &[Field::Stage("ssh login"), Field::Code(1045), Field::Count(1)]);
        let path = folders.logs.join("app.log");
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().map(|l| l.split_once(' ').unwrap().1).collect();
        assert_eq!(
            lines,
            ["connected job=7 server=8.4.9 ms=12", "failed stage=ssh login code=1045 count=1"]
        );
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);

        OpenOptions::new().write(true).open(&path).unwrap().set_len(LIMIT).unwrap();
        log.write("again", &[]);
        assert!(fs::metadata(&path).unwrap().len() < 100);
        assert!(folders.logs.join("app.old.log").exists());
    }

    #[test]
    fn a_crash_report_leaves_out_the_panics_text() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::inside(root.path()).unwrap();
        let before = std::panic::take_hook();
        record_crashes(&folders);
        let secret = String::from("MARKER");
        let _ = std::thread::spawn(move || panic!("a value: {secret}")).join();
        std::panic::set_hook(before);
        let text = fs::read_to_string(folders.logs.join("crash.log")).unwrap();
        assert!(text.contains("log.rs"), "{text}");
        assert!(!text.contains("MARKER"));
    }
}
