use std::path::PathBuf;

use crate::{Folders, StoreError, files};

/// Enough to rank by. Older ones no longer matter.
const LIMIT: usize = 200;

/// The suggestions a user accepted lately, for each profile. Holds names of
/// tables, columns and keywords only, never values or query text.
#[derive(Debug)]
pub struct RecentStore {
    folder: PathBuf,
}

impl RecentStore {
    /// Uses the app's data folder.
    pub fn new(folders: &Folders) -> Self {
        Self { folder: folders.data.join("recent") }
    }

    fn path(&self, profile: &str) -> PathBuf {
        self.folder.join(files::file_name(profile, "json"))
    }

    /// The names, latest first. Empty if there are none or the file is damaged.
    pub fn load(&self, profile: &str) -> Vec<String> {
        let bytes = files::read(&self.path(profile)).ok().flatten().unwrap_or_default();
        let mut names: Vec<String> = serde_json::from_slice(&bytes).unwrap_or_default();
        names.truncate(LIMIT);
        names
    }

    /// Writes the names, latest first.
    pub fn save(&self, profile: &str, names: &[String]) -> Result<(), StoreError> {
        crate::paths::private_folder(&self.folder)?;
        let names = &names[..names.len().min(LIMIT)];
        let bytes = serde_json::to_vec(names)
            .map_err(|_| StoreError::Damaged("The recent names cannot be written.".into()))?;
        Ok(files::replace(&self.path(profile), &bytes)?)
    }

    /// Puts a name first.
    pub fn add(names: &mut Vec<String>, name: String) {
        names.retain(|n| *n != name);
        names.insert(0, name);
        names.truncate(LIMIT);
    }

    /// Deletes a profile's names.
    pub fn delete(&self, profile: &str) -> Result<(), StoreError> {
        Ok(files::remove(&self.path(profile))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_name_comes_first() {
        let root = tempfile::tempdir().unwrap();
        let store = RecentStore::new(&Folders::inside(root.path()).unwrap());
        assert!(store.load("a").is_empty());
        let mut names = Vec::new();
        for name in ["orders", "id", "orders"] {
            RecentStore::add(&mut names, name.into());
        }
        store.save("a", &names).unwrap();
        assert_eq!(store.load("a"), ["orders", "id"]);
        std::fs::write(store.path("a"), "[1, ").unwrap();
        assert!(store.load("a").is_empty());
        for i in 0..300 {
            RecentStore::add(&mut names, i.to_string());
        }
        assert_eq!((names.len(), &*names[0]), (LIMIT, "299"));
        store.delete("a").unwrap();
    }
}
