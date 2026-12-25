//! Only one copy of the app may use the data folder (FIL-6).

use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::OpenOptionsExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    thread,
    time::Duration,
};

use crate::{Folders, files};

/// Nothing sends more, and a stuck sender must not block the others.
const PATIENCE: Duration = Duration::from_secs(1);
const LONGEST: u64 = 1024 * 1024;

/// Proof that this process owns the data folder. The system takes it back when
/// the process ends, however it ends.
#[derive(Debug)]
pub struct Instance {
    _lock: File,
    socket: PathBuf,
}

impl Instance {
    /// Claims the folder. If another copy has it, asks that one to come to the
    /// front and open these files, and returns `None`.
    pub fn claim(folders: &Folders, open: &[PathBuf]) -> io::Result<Option<Self>> {
        let path = folders.data.join("lock");
        let lock =
            OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(path)?;
        let socket = folders.data.join("socket");
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self { _lock: lock, socket })),
            Err(std::fs::TryLockError::WouldBlock) => {
                let text = serde_json::to_vec(open)?;
                // It may be starting or ending just now. There is no more to do.
                let _ = UnixStream::connect(&socket).and_then(|mut stream| {
                    stream.set_write_timeout(Some(PATIENCE))?;
                    stream.write_all(&text)?;
                    stream.shutdown(Shutdown::Write)
                });
                Ok(None)
            }
            Err(std::fs::TryLockError::Error(error)) => Err(error),
        }
    }

    /// Calls `heard` on a thread of its own whenever another copy was started,
    /// with the files it was to open.
    pub fn listen(&self, heard: impl Fn(Vec<PathBuf>) + Send + 'static) -> io::Result<()> {
        // Left by a copy that crashed. We hold the lock, so it is nobody's.
        files::remove(&self.socket)?;
        let listener = UnixListener::bind(&self.socket)?;
        thread::Builder::new().name("instance".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut text = Vec::new();
                // Fails if the other side is done already, and then nothing blocks.
                let _ = stream.set_read_timeout(Some(PATIENCE));
                let read = stream.take(LONGEST).read_to_end(&mut text);
                if read.is_ok() {
                    heard(serde_json::from_slice(&text).unwrap_or_default());
                }
            }
        })?;
        Ok(())
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // While the lock is still held.
        let _ = files::remove(&self.socket);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn a_second_copy_calls_the_first() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::inside(root.path()).unwrap();
        let first = Instance::claim(&folders, &[]).unwrap().unwrap();
        // Even a socket that a crash left behind is no obstacle.
        drop(UnixListener::bind(&first.socket).unwrap());
        let (sender, heard) = mpsc::channel();
        first.listen(move |files| sender.send(files).unwrap()).unwrap();
        let files = [PathBuf::from("/a b.sql")];
        assert!(Instance::claim(&folders, &files).unwrap().is_none());
        assert_eq!(heard.recv_timeout(PATIENCE).unwrap(), files);
        assert!(Instance::claim(&folders, &[]).unwrap().is_none());
        assert_eq!(heard.recv_timeout(PATIENCE).unwrap(), [""; 0].map(PathBuf::from));
        drop(first);
        assert!(Instance::claim(&folders, &[]).unwrap().is_some());
    }
}
