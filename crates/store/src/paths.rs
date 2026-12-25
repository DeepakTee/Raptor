use std::{
    fs::{self, DirBuilder, Permissions},
    io,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

/// Where the app keeps its files. Only the owner can read them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    /// Connection profiles, settings and themes.
    pub config: PathBuf,
    /// Scratch files, closed tabs and session state.
    pub data: PathBuf,
    /// Can be deleted at any time.
    pub cache: PathBuf,
    /// Logs and crash reports.
    pub logs: PathBuf,
}

impl Folders {
    /// The usual places on macOS, in the user's `Library`.
    pub fn for_app(name: &str) -> io::Result<Self> {
        let home = std::env::home_dir().filter(|h| h.is_absolute());
        let library = home.ok_or(io::ErrorKind::NotFound)?.join("Library");
        let support = library.join("Application Support").join(name);
        Self {
            config: support.join("config"),
            data: support.join("data"),
            cache: library.join("Caches").join(name),
            logs: library.join("Logs").join(name),
        }
        .create()
    }

    /// Everything below one folder, for tests and trying things out.
    pub fn inside(root: &Path) -> io::Result<Self> {
        Self {
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
            logs: root.join("logs"),
        }
        .create()
    }

    fn create(self) -> io::Result<Self> {
        for folder in [&self.config, &self.data, &self.cache, &self.logs] {
            private_folder(folder)?;
        }
        Ok(self)
    }
}

/// Makes a folder that only the owner can open, and its missing parents.
pub(crate) fn private_folder(folder: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    // It may be older than this rule.
    fs::set_permissions(folder, Permissions::from_mode(0o700))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_owner_can_open_the_folders() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("cache")).unwrap();
        let folders = Folders::inside(root.path()).unwrap();
        for folder in [&folders.config, &folders.data, &folders.cache, &folders.logs] {
            assert_eq!(fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700);
        }
    }
}
