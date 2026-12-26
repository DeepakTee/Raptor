//! The queries that the user keeps under a name. Written by hand and hard to
//! replace, so a file that makes no sense is never overwritten.

use std::{fmt, path::PathBuf};

use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::{Folders, StoreError, files};

/// The version of the file.
const VERSION: i64 = 1;

/// A query with a name.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Favorite {
    /// Never changes.
    pub id: String,
    /// What the user calls it.
    pub name: String,
    /// The word to type for it.
    pub alias: String,
    /// The query.
    pub statement: String,
    /// The kind of database it is for, by the name that profiles use. Missing
    /// means all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// Fields of another version of the app.
    #[serde(flatten)]
    pub unknown: Table,
}

impl Favorite {
    /// A new one, with an id of its own.
    pub fn new(
        name: impl Into<String>,
        alias: impl Into<String>,
        statement: impl Into<String>,
    ) -> Self {
        Self {
            id: files::new_id(),
            name: name.into(),
            alias: alias.into(),
            statement: statement.into(),
            engine: None,
            unknown: Table::new(),
        }
    }
}

impl fmt::Debug for Favorite {
    /// Leaves out the query and its names (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Favorite").finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: i64,
    #[serde(default)]
    favorite: Vec<Favorite>,
    #[serde(flatten)]
    unknown: Table,
}

/// The file with every favorite.
#[derive(Debug)]
pub struct FavoriteStore {
    path: PathBuf,
}

impl FavoriteStore {
    /// Uses the app's config folder.
    pub fn new(folders: &Folders) -> Self {
        Self { path: folders.config.join("favorites.toml") }
    }

    /// Every favorite, in the file's order.
    pub fn list(&self) -> Result<Vec<Favorite>, StoreError> {
        Ok(self.read()?.favorite)
    }

    /// Adds a favorite, or replaces the one with its id.
    pub fn save(&self, favorite: Favorite) -> Result<(), StoreError> {
        self.change(|all| match all.iter_mut().find(|f| f.id == favorite.id) {
            Some(old) => *old = favorite,
            None => all.push(favorite),
        })
    }

    /// Removes a favorite, if it exists.
    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        self.change(|all| all.retain(|f| f.id != id))
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Favorite>)) -> Result<(), StoreError> {
        let _lock = files::lock(&self.path)?;
        // Fails, and so changes nothing, if the file makes no sense.
        let mut document = self.read()?;
        change(&mut document.favorite);
        let text = toml::to_string_pretty(&document)
            .map_err(|_| StoreError::Damaged("The favorites cannot be written.".into()))?;
        Ok(files::replace(&self.path, text.as_bytes())?)
    }

    fn read(&self) -> Result<Document, StoreError> {
        let Some(bytes) = files::read(&self.path)? else {
            return Ok(Document { version: VERSION, favorite: Vec::new(), unknown: Table::new() });
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| StoreError::Damaged("The favorites file is not UTF-8 text.".into()))?;
        // The parser's own text quotes the file, so only the line is passed on.
        let damaged = |error: toml::de::Error| {
            let before = error.span().and_then(|s| text.get(..s.start));
            StoreError::Damaged(match before.map(|t| t.matches('\n').count() + 1) {
                Some(line) => format!("The favorites file has a mistake near line {line}."),
                None => "The favorites file has a mistake.".into(),
            })
        };
        let mut table: Table = text.parse().map_err(damaged)?;
        // A file written by hand may not say.
        match table.get("version").map_or(Some(VERSION), Value::as_integer) {
            Some(VERSION) => {}
            Some(version) if version > VERSION => return Err(StoreError::TooNew),
            _ => {
                let why = "The favorites file has an unknown version.";
                return Err(StoreError::Damaged(why.into()));
            }
        }
        table.insert("version".into(), VERSION.into());
        table.try_into().map_err(damaged)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn store() -> (tempfile::TempDir, FavoriteStore) {
        let root = tempfile::tempdir().unwrap();
        let store = FavoriteStore::new(&Folders::inside(root.path()).unwrap());
        (root, store)
    }

    #[test]
    fn favorites_come_back_as_they_were_saved() {
        let (_root, store) = store();
        assert_eq!(store.list().unwrap(), []);
        let texts = [
            "SELECT 1",
            "SELECT 'é ''' AS \"x\",\n\t`b\\`\r\nFROM t -- '''\n",
            "\n  SELECT \"\"\"\n",
        ];
        let mut all: Vec<_> = texts.iter().map(|text| Favorite::new("Näme", "a", *text)).collect();
        for favorite in &all {
            store.save(favorite.clone()).unwrap();
        }
        assert_eq!(store.list().unwrap(), all);
        all[0].name = "Other".into();
        all[0].engine = Some("mysql".into());
        store.save(all[0].clone()).unwrap();
        store.delete(&all.remove(1).id).unwrap();
        store.delete("nobody").unwrap();
        assert_eq!(store.list().unwrap(), all);
        assert!(!format!("{:?}", Favorite::new("MARKER", "MARKER", "MARKER")).contains("MARKER"));
    }

    #[test]
    fn a_file_that_makes_no_sense_is_left_alone() {
        let (_root, store) = store();
        for (text, expected) in [
            ("version = 1\n[[favorite]]\nid = \"MARKER\n", "near line 3"),
            ("version = 2\n", "newer version"),
            ("version = 0\n", "unknown version"),
            ("[[favorite]]\nid = \"a\"\n", "mistake"),
        ] {
            fs::write(&store.path, text).unwrap();
            let error = store.list().unwrap_err().to_string();
            assert!(error.contains(expected) && !error.contains("MARKER"), "{error}");
            assert!(store.save(Favorite::new("a", "a", "a")).is_err());
            assert!(store.delete("a").is_err());
            assert_eq!(fs::read_to_string(&store.path).unwrap(), text);
        }
    }

    #[test]
    fn fields_of_another_version_stay() {
        let (_root, store) = store();
        let text = "later = 1\n[[favorite]]\nid = \"a\"\nname = \"n\"\nalias = \"x\"\n\
                    statement = \"SELECT 1\"\ncolor = \"red\"\n";
        fs::write(&store.path, text).unwrap();
        assert_eq!(store.list().unwrap()[0].engine, None, "from version 1");
        store.save(Favorite::new("b", "b", "b")).unwrap();
        let text = fs::read_to_string(&store.path).unwrap();
        assert!(text.contains("later = 1") && text.contains("color = \"red\""), "{text}");
    }
}
