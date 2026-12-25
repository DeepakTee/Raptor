//! Replacing our own files. The user's `.sql` files have stricter rules.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

/// Reads a file. `None` if there is none.
pub(crate) fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Unique for this user: the time in nanoseconds and the process.
pub(crate) fn new_id() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let nanoseconds = now.map_or(0, |now| now.as_nanos());
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let number = LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{nanoseconds:x}-{:x}-{number:x}", std::process::id())
}

/// Holds a lock beside a file until the result is dropped. Two windows or a
/// command-line tool may change the file at the same time.
pub(crate) fn lock(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    let lock =
        options.create(true).truncate(false).write(true).open(path.with_extension("lock"))?;
    lock.lock()?;
    Ok(lock)
}

/// Whether to wait until the disk has it. A crash of the app loses nothing
/// without that, but a power cut may.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flush {
    Yes,
    No,
}

/// Why a file was not replaced.
#[derive(Debug)]
pub(crate) enum Problem {
    /// The new file beside it could not be made.
    NoNewFile(io::Error),
    /// Something failed after that.
    Later(io::Error),
}

impl From<Problem> for io::Error {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::NoNewFile(error) | Problem::Later(error) => error,
        }
    }
}

/// Replaces a file as a whole: a reader or a crash sees the old or the new one,
/// never a part. Only the owner can read it.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    Ok(replace_like(path, bytes, Like::Private, Flush::Yes)?)
}

/// What a new file takes besides its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Like<'a> {
    /// Only the owner can read it. For our own files.
    Private,
    /// As the user's other programs make files.
    Usual,
    /// Permissions, access lists and extended attributes of this one.
    File(&'a Path),
}

/// Writes a file for the user piece by piece. It replaces an older one only once
/// it is complete, and nothing is left of it if that fails.
pub fn export(path: &Path, write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    let write = |file: &mut File| {
        let mut buffer = io::BufWriter::with_capacity(256 * 1024, file);
        write(&mut buffer)?;
        buffer.flush()
    };
    Ok(replace_with(path, write, Like::Usual, Flush::Yes)?)
}

/// The same, with a choice of what else the new file gets.
pub(crate) fn replace_like(
    path: &Path,
    bytes: &[u8],
    like: Like<'_>,
    flush: Flush,
) -> Result<(), Problem> {
    replace_with(path, |file| file.write_all(bytes), like, flush)
}

fn replace_with(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    like: Like<'_>,
    flush: Flush,
) -> Result<(), Problem> {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let number = LAST.fetch_add(1, Ordering::Relaxed);
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(format!(".{}-{number}.tmp", std::process::id()));
    let new = path.with_file_name(name);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    if like == Like::Private {
        options.mode(0o600);
    }
    // Nothing to remove if this fails: the file is not there, or not ours.
    let mut file =
        step(Step::Make).and_then(|()| options.open(&new)).map_err(Problem::NoNewFile)?;
    let written = (|| {
        if let Like::File(like) = like {
            step(Step::Copy)?;
            copy(like, &new)?;
            file.set_len(0)?;
        }
        step(Step::Write)?;
        write(&mut file)?;
        step(Step::Flush)?;
        if flush == Flush::Yes {
            file.sync_all()?;
        }
        step(Step::Rename)?;
        fs::rename(&new, path)
    })();
    if let Err(error) = written {
        // The first error is the one to report.
        let _ = fs::remove_file(&new);
        return Err(Problem::Later(error));
    }
    if flush == Flush::Yes {
        // Makes the rename itself last, too. The file is in place, so a folder
        // that cannot be opened for this is no failure.
        let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
        let _ = File::open(folder.unwrap_or(Path::new("."))).and_then(|f| f.sync_all());
    }
    Ok(())
}

/// Copies a file over another, with permissions, access list and extended
/// attributes. Rust's own copy leaves out the access list, and the system's call
/// for it is not a safe one, so this uses the system's tool.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let output = std::process::Command::new("/bin/cp").arg("-p").arg(from).arg(to).output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other("its permissions cannot be copied"))
}

/// The steps of a write, at which tests can make it fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Make,
    Copy,
    Write,
    Flush,
    Rename,
}

#[cfg(not(test))]
fn step(_: Step) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
thread_local! {
    pub(crate) static FAIL_AT: std::cell::Cell<Option<(Step, io::ErrorKind)>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn step(now: Step) -> io::Result<()> {
    match FAIL_AT.get() {
        Some((at, kind)) if at == now => Err(kind.into()),
        _ => Ok(()),
    }
}

/// A short number for a content. Stays the same between versions.
pub(crate) fn sum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |sum, b| {
        (sum ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Removes a file, if there is one.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// A file name for a profile's id. Ids we make are safe; one written by hand may
/// not be, and must not lead out of the folder.
pub(crate) fn file_name(id: &str, extension: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if !id.is_empty() && id.len() <= 64 && id.chars().all(safe) {
        return format!("{id}.{extension}");
    }
    let sum = sum(id.as_bytes());
    format!("other.{sum:016x}.{extension}")
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn a_file_is_replaced_whole_and_private() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.toml");
        assert_eq!(read(&path).unwrap(), None);
        for text in ["first", "second"] {
            replace(&path, text.as_bytes()).unwrap();
            assert_eq!(read(&path).unwrap().unwrap(), text.as_bytes());
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1, "nothing is left over");
        assert!(replace(&folder.path().join("missing/a"), b"").is_err());
        remove(&path).unwrap();
        remove(&path).unwrap();
    }

    #[test]
    fn an_export_that_fails_leaves_the_old_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.csv");
        export(&path, |out| out.write_all(b"old")).unwrap();
        let result = export(&path, |out| {
            out.write_all(&[b'x'; 1_000_000])?;
            Err(io::ErrorKind::Interrupted.into())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1, "nothing is left over");
    }

    #[test]
    fn no_id_leads_out_of_the_folder() {
        assert_eq!(file_name("work-1", "json"), "work-1.json");
        for id in ["../../x", "a/b", "", ".", "ü"] {
            let name = file_name(id, "json");
            assert!(name.starts_with("other.") && !name.contains('/'), "{name}");
        }
        assert_ne!(file_name("a/b", "json"), file_name("a/c", "json"));
    }
}
