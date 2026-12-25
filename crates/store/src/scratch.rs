//! Text that the user has not saved anywhere: scratch files, closed ones, and
//! backups of unsaved changes to their own files.

use std::{
    fs::{self, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    Folders, Stamp, TextFormat,
    files::{self, Flush, Like},
};

/// How long a closed scratch file can be opened again.
const KEEP_CLOSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// A scratch file that was closed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedScratch {
    /// Where it is now.
    pub path: PathBuf,
    /// What it was called.
    pub name: String,
    /// When it was closed.
    pub closed: SystemTime,
}

/// Unsaved changes to one of the user's files.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    /// The user's file.
    pub file: PathBuf,
    /// The text with the changes.
    pub text: String,
    /// How the file is written.
    pub format: TextFormat,
    /// The content that the changes were made to.
    pub based_on: Stamp,
}

impl std::fmt::Debug for Backup {
    /// Leaves out the text, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backup").finish_non_exhaustive()
    }
}

/// The folders for text that is saved nowhere else.
#[derive(Clone, Debug)]
pub struct ScratchStore {
    scratch: PathBuf,
    closed: PathBuf,
    backups: PathBuf,
}

impl ScratchStore {
    /// Uses the app's data folder.
    pub fn new(folders: &Folders) -> io::Result<Self> {
        let store = Self {
            scratch: folders.data.join("scratch"),
            closed: folders.data.join("closed"),
            backups: folders.data.join("backups"),
        };
        for folder in [&store.scratch, &store.closed, &store.backups] {
            crate::paths::private_folder(folder)?;
        }
        Ok(store)
    }

    /// Makes an empty scratch file, `query-1.sql` or the next free number.
    pub fn create(&self) -> io::Result<PathBuf> {
        for number in 1_u32.. {
            let path = self.scratch.join(format!("query-{number}.sql"));
            match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
                Ok(_) => return Ok(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Whether a path is one of the scratch files.
    pub fn owns(&self, path: &Path) -> bool {
        path.parent() == Some(&self.scratch)
    }

    /// Writes a scratch file. Survives a crash of the app at any moment, but does
    /// not wait for the disk (FIL-2).
    pub fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        if !self.owns(path) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(files::replace_like(path, text.as_bytes(), Like::Private, Flush::No)?)
    }

    /// Every scratch file, in the order of their numbers. Includes those that no
    /// tab knows of any more, because the session was lost.
    pub fn list(&self) -> io::Result<Vec<PathBuf>> {
        let mut found = sql_files(&self.scratch)?;
        let number = |path: &PathBuf| {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let number = name.strip_prefix("query-").and_then(|n| n.parse().ok());
            (number.unwrap_or(u32::MAX), name)
        };
        found.sort_by_key(number);
        Ok(found)
    }

    /// Moves a scratch file to the closed ones. An empty one is just deleted.
    pub fn close(&self, path: &Path) -> io::Result<Option<ClosedScratch>> {
        if !self.owns(path) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let Some(bytes) = files::read(path)? else { return Ok(None) };
        if bytes.iter().all(u8::is_ascii_whitespace) {
            files::remove(path)?;
            return Ok(None);
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let mut time = now.as_millis();
        let target = loop {
            let target = self.closed.join(format!("{time}-{name}"));
            if !target.exists() {
                break target;
            }
            time += 1;
        };
        fs::rename(path, &target)?;
        Ok(read_closed(&target))
    }

    /// The closed scratch files, latest first. Deletes those that are too old.
    pub fn closed(&self, now: SystemTime) -> io::Result<Vec<ClosedScratch>> {
        let mut found = Vec::new();
        for closed in sql_files(&self.closed)?.iter().filter_map(|path| read_closed(path)) {
            let age = now.duration_since(closed.closed).unwrap_or_default();
            if age > KEEP_CLOSED {
                files::remove(&closed.path)?;
            } else {
                found.push(closed);
            }
        }
        found.sort_by(|a, b| (b.closed, &b.path).cmp(&(a.closed, &a.path)));
        Ok(found)
    }

    /// Makes a closed scratch file an open one again, under its old name if that
    /// is free.
    pub fn reopen(&self, closed: &Path) -> io::Result<PathBuf> {
        let Some(ClosedScratch { path, name, .. }) =
            read_closed(closed).filter(|c| c.path.parent() == Some(&self.closed))
        else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let old = self.scratch.join(name);
        // A link fails if the name is taken, where renaming would replace it.
        let target = match fs::hard_link(&path, &old) {
            Ok(()) => {
                files::remove(&path)?;
                return Ok(old);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => self.create()?,
            Err(error) => return Err(error),
        };
        fs::rename(path, &target)?;
        Ok(target)
    }

    /// Deletes a scratch file whose text is safely saved elsewhere.
    pub fn remove(&self, path: &Path) -> io::Result<()> {
        if self.owns(path) { files::remove(path) } else { Err(io::ErrorKind::InvalidInput.into()) }
    }

    fn backup_path(&self, file: &Path) -> PathBuf {
        let sum = files::sum(file.as_os_str().as_encoded_bytes());
        self.backups.join(format!("{sum:016x}.json"))
    }

    /// Keeps unsaved changes to the user's file, in case the app crashes.
    pub fn back_up(&self, backup: &Backup) -> io::Result<()> {
        let bytes = serde_json::to_vec(backup)?;
        Ok(files::replace_like(&self.backup_path(&backup.file), &bytes, Like::Private, Flush::No)?)
    }

    /// Forgets the changes, once they are saved or the user gave them up.
    pub fn forget_backup(&self, file: &Path) -> io::Result<()> {
        files::remove(&self.backup_path(file))
    }

    /// Every backup. One that is left at launch was not saved.
    pub fn backups(&self) -> io::Result<Vec<Backup>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(&self.backups)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "json")
                && let Some(bytes) = files::read(&path)?
                && let Ok(backup) = serde_json::from_slice(&bytes)
            {
                found.push(backup);
            }
        }
        found.sort_by(|a: &Backup, b| a.file.cmp(&b.file));
        Ok(found)
    }
}

/// The `.sql` files in a folder, without half-written ones, which start with a dot.
fn sql_files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let hidden = path.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"."));
        if !hidden && path.extension().is_some_and(|e| e == "sql") {
            found.push(path);
        }
    }
    Ok(found)
}

fn read_closed(path: &Path) -> Option<ClosedScratch> {
    let (time, name) = path.file_name()?.to_str()?.split_once('-')?;
    let closed = UNIX_EPOCH.checked_add(Duration::from_millis(time.parse().ok()?))?;
    Some(ClosedScratch { path: path.into(), name: name.into(), closed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, ScratchStore) {
        let root = tempfile::tempdir().unwrap();
        let store = ScratchStore::new(&Folders::inside(root.path()).unwrap()).unwrap();
        (root, store)
    }

    fn name(path: &Path) -> &str {
        path.file_name().unwrap().to_str().unwrap()
    }

    #[test]
    fn scratch_files_are_numbered_and_come_back() {
        let (_root, store) = store();
        let paths: Vec<_> = (0..11).map(|_| store.create().unwrap()).collect();
        assert_eq!(name(&paths[0]), "query-1.sql");
        assert_eq!(store.list().unwrap(), paths, "2 comes before 10");
        store.write(&paths[1], "SELECT 1").unwrap();
        assert!(store.write(Path::new("/tmp/elsewhere.sql"), "x").is_err());

        let closed = store.close(&paths[1]).unwrap().unwrap();
        assert_eq!(closed.name, "query-2.sql");
        assert!(!paths[1].exists());
        assert_eq!(store.close(&paths[2]).unwrap(), None, "empty ones are deleted");
        assert_eq!(store.closed(SystemTime::now()).unwrap(), std::slice::from_ref(&closed));

        // Its name is free again, then taken.
        assert_eq!(store.reopen(&closed.path).unwrap(), paths[1]);
        assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "SELECT 1");
        let closed = store.close(&paths[1]).unwrap().unwrap();
        assert_eq!(store.create().unwrap(), paths[1]);
        assert_eq!(name(&store.reopen(&closed.path).unwrap()), "query-3.sql");
        assert!(store.closed(SystemTime::now()).unwrap().is_empty());
        assert!(store.reopen(&paths[0]).is_err(), "not a closed one");
    }

    #[test]
    fn closed_files_are_kept_for_thirty_days() {
        let (_root, store) = store();
        let path = store.create().unwrap();
        store.write(&path, "SELECT 1").unwrap();
        store.close(&path).unwrap();
        let day = Duration::from_secs(24 * 60 * 60);
        assert_eq!(store.closed(SystemTime::now() + 29 * day).unwrap().len(), 1);
        assert_eq!(store.closed(SystemTime::now() + 31 * day).unwrap().len(), 0);
        assert_eq!(store.closed(SystemTime::now()).unwrap().len(), 0);
    }

    #[test]
    fn a_backup_lives_until_the_file_is_saved() {
        let (_root, store) = store();
        let backup = Backup {
            file: "/queries/top.sql".into(),
            text: "SELECT 'ü'\n".into(),
            format: TextFormat { mark: true, ..TextFormat::default() },
            based_on: Stamp::of(b"old"),
        };
        store.back_up(&backup).unwrap();
        let newer = Backup { text: "SELECT 2".into(), ..backup.clone() };
        store.back_up(&newer).unwrap();
        fs::write(store.backups.join("damaged.json"), "{").unwrap();
        assert_eq!(store.backups().unwrap(), std::slice::from_ref(&newer));
        store.forget_backup(&newer.file).unwrap();
        assert!(store.backups().unwrap().is_empty());
        assert!(!format!("{backup:?}").contains("SELECT"));
    }
}
