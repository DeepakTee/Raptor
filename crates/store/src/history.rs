//! The statements that the user has run. One line of JSON for each, so that a new
//! one is only added at the end and a damaged one costs nothing else.

use std::{
    fmt,
    fs::OpenOptions,
    io::{self, Write as _},
    os::unix::fs::OpenOptionsExt as _,
    path::PathBuf,
    sync::{Mutex, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{Folders, StoreError, files};

/// At this size, the older half of the file goes.
const LIMIT: usize = 16 * 1024 * 1024;
/// A longer statement is mostly values, and would push out many others.
const LONGEST: usize = 256 * 1024;

/// How a statement has ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PastEnd {
    /// It returned this many rows.
    Rows(u64),
    /// It returned none, and changed this many.
    Changed(u64),
    /// It failed, with the server's code if there was one. The message is not
    /// kept.
    Failed(Option<String>),
    /// The user stopped it.
    Cancelled,
}

/// A statement that was run.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PastRun {
    /// When it was sent, in milliseconds since 1970.
    pub at: u64,
    /// The id of the profile.
    pub profile: String,
    /// What the profile was called.
    pub profile_name: String,
    /// The default schema.
    pub schema: Option<String>,
    /// Its exact text.
    pub statement: String,
    /// How it has ended.
    pub end: PastEnd,
    /// How long it took, in milliseconds, up to the last row.
    pub took: u64,
    /// How long the first result took to begin, in milliseconds. The rest is
    /// reading rows. `None` if there was no result.
    pub first: Option<u64>,
    /// The size of the values that came back, in bytes.
    pub bytes: Option<u64>,
}

impl PastRun {
    /// When it was sent.
    pub fn started(&self) -> SystemTime {
        UNIX_EPOCH.checked_add(Duration::from_millis(self.at)).unwrap_or(UNIX_EPOCH)
    }
}

impl fmt::Debug for PastRun {
    /// Leaves out the statement and all names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut f = f.debug_struct("PastRun");
        f.field("at", &self.at).field("took", &self.took).finish_non_exhaustive()
    }
}

/// The file with the statements.
#[derive(Debug)]
pub struct HistoryStore {
    path: PathBuf,
    limit: usize,
    /// Held while the file changes.
    writing: Mutex<()>,
}

impl HistoryStore {
    /// Uses the app's data folder.
    pub fn new(folders: &Folders) -> Self {
        let path = folders.data.join("history.jsonl");
        Self { path, limit: LIMIT, writing: Mutex::new(()) }
    }

    /// Adds a statement. Leaves out one that is very long.
    pub fn add(&self, run: &PastRun) -> Result<(), StoreError> {
        if run.statement.len() > LONGEST {
            return Ok(());
        }
        // Begins with the line break, so that a line that a crash has cut does
        // not take this one with it.
        let mut line = vec![b'\n'];
        serde_json::to_writer(&mut line, run).map_err(io::Error::from)?;
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let size = std::fs::metadata(&self.path).map_or(0, |m| m.len());
        if size + line.len() as u64 > self.limit as u64 {
            self.shorten()?;
        }
        let mut options = OpenOptions::new();
        let mut file = options.append(true).create(true).mode(0o600).open(&self.path)?;
        Ok(file.write_all(&line)?)
    }

    /// Keeps the newer half.
    fn shorten(&self) -> io::Result<()> {
        let bytes = files::read(&self.path)?.unwrap_or_default();
        let half = &bytes[bytes.len().saturating_sub(self.limit / 2)..];
        let start = half.iter().position(|b| *b == b'\n').unwrap_or(half.len());
        files::replace(&self.path, &half[start..])
    }

    /// The last statements, latest first. Lines that make no sense are left out.
    pub fn latest(&self, most: usize) -> Result<Vec<PastRun>, StoreError> {
        let bytes = files::read(&self.path)?.unwrap_or_default();
        let lines = bytes.rsplit(|b| *b == b'\n');
        Ok(lines.filter_map(|line| serde_json::from_slice(line).ok()).take(most).collect())
    }

    /// Deletes all of it.
    pub fn clear(&self) -> Result<(), StoreError> {
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(files::remove(&self.path)?)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    use super::*;

    fn run(at: u64, statement: &str) -> PastRun {
        PastRun {
            at,
            profile: "p".into(),
            profile_name: "Local".into(),
            schema: Some("shop".into()),
            statement: statement.into(),
            end: PastEnd::Rows(3),
            took: 12,
            first: Some(5),
            bytes: Some(40),
        }
    }

    #[test]
    fn statements_come_back_latest_first() {
        let root = tempfile::tempdir().unwrap();
        let store = HistoryStore::new(&Folders::inside(root.path()).unwrap());
        assert_eq!(store.latest(9).unwrap(), []);
        store.add(&run(1, "SELECT 'é\n\"x\"'")).unwrap();
        // A crash in the middle of a line costs only that one.
        let mut file = OpenOptions::new().append(true).open(&store.path).unwrap();
        file.write_all(b"\n{\"at\":5,\"prof").unwrap();
        store.add(&run(2, "SELECT 2")).unwrap();
        store.add(&run(3, &"x".repeat(LONGEST + 1))).unwrap();
        assert_eq!(store.latest(9).unwrap(), [run(2, "SELECT 2"), run(1, "SELECT 'é\n\"x\"'")]);
        assert_eq!(store.latest(1).unwrap(), [run(2, "SELECT 2")]);
        assert_eq!(fs::metadata(&store.path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!format!("{:?}", run(1, "MARKER")).contains("MARKER"));
        store.clear().unwrap();
        store.clear().unwrap();
        assert_eq!(store.latest(9).unwrap(), []);
    }

    #[test]
    fn a_line_without_measurements_can_be_read() {
        let mut line = serde_json::to_value(run(1, "SELECT 1")).unwrap();
        let fields = line.as_object_mut().unwrap();
        fields.remove("first");
        fields.remove("bytes");
        let read: PastRun = serde_json::from_value(line).unwrap();
        assert_eq!(read, PastRun { first: None, bytes: None, ..run(1, "SELECT 1") });
    }

    #[test]
    fn the_oldest_go_when_there_are_too_many() {
        let root = tempfile::tempdir().unwrap();
        let mut store = HistoryStore::new(&Folders::inside(root.path()).unwrap());
        store.limit = 4000;
        for at in 0..200 {
            store.add(&run(at, "SELECT 1")).unwrap();
            assert!(fs::metadata(&store.path).unwrap().len() <= 4000);
        }
        let kept: Vec<_> = store.latest(999).unwrap().iter().map(|run| run.at).collect();
        assert!(kept.len() >= 10, "{kept:?}");
        let expected: Vec<_> = (0..200).rev().take(kept.len()).collect();
        assert_eq!(kept, expected);
    }
}
