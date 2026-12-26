//! Settings that the user may also edit by hand, and theme files.

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};
use toml::Table;

use crate::{Folders, StoreError, files};

/// The user's settings. A missing field has its usual value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `system`, or the name of a theme.
    pub theme: String,
    /// The size of the interface's text.
    pub interface_size: f32,
    /// The size of the text in the editor and the results.
    pub editor_size: f32,
    /// The font of the editor and the results. Empty for the bundled one.
    pub editor_font: String,
    /// Fields of another version of the app.
    #[serde(flatten)]
    pub unknown: Table,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            interface_size: 13.0,
            editor_size: 14.0,
            editor_font: String::new(),
            unknown: Table::new(),
        }
    }
}

/// A theme file, not yet read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeFile {
    /// The file's name without `.toml`.
    pub name: String,
    /// Its content.
    pub text: String,
}

/// The settings file and the themes folder.
#[derive(Clone, Debug)]
pub struct SettingsStore {
    file: PathBuf,
    themes: PathBuf,
}

impl SettingsStore {
    /// Uses the app's config folder.
    pub fn new(folders: &Folders) -> Self {
        Self { file: folders.config.join("settings.toml"), themes: folders.config.join("themes") }
    }

    /// Where the user puts theme files.
    pub fn themes_folder(&self) -> &PathBuf {
        &self.themes
    }

    /// The settings. The usual ones if there is no file.
    pub fn load(&self) -> Result<Settings, StoreError> {
        let Some(bytes) = files::read(&self.file)? else { return Ok(Settings::default()) };
        let text = String::from_utf8_lossy(&bytes);
        toml::from_str(&text).map_err(|error| {
            let line = error.span().map(|s| text[..s.start.min(text.len())].lines().count().max(1));
            let place = line.map(|l| format!(" near line {l}")).unwrap_or_default();
            StoreError::Damaged(format!("settings.toml cannot be read{place}."))
        })
    }

    /// Writes what differs between two settings. Everything else stays as it is in
    /// the file, which the user may have edited since it was read. Refuses to replace
    /// a file that makes no sense, which the user may still want to repair.
    pub fn change(&self, old: &Settings, new: &Settings) -> Result<(), StoreError> {
        let unwritable = || StoreError::Damaged("The settings cannot be written.".into());
        let table = |settings: &Settings| Table::try_from(settings).map_err(|_| unwritable());
        let (mut now, old) = (table(&self.load()?)?, table(old)?);
        let changed = table(new)?.into_iter().filter(|(name, value)| old.get(name) != Some(value));
        now.extend(changed);
        let text = toml::to_string_pretty(&now).map_err(|_| unwritable())?;
        Ok(files::replace(&self.file, text.as_bytes())?)
    }

    /// The user's theme files, by name. Files that cannot be read are left out.
    pub fn themes(&self) -> Vec<ThemeFile> {
        let entries = fs::read_dir(&self.themes).into_iter().flatten().flatten();
        let mut found: Vec<_> = entries
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "toml"))
            .filter_map(|path| {
                let name = path.file_stem()?.to_str()?.to_owned();
                Some(ThemeFile { name, text: fs::read_to_string(&path).ok()? })
            })
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_and_themes_are_plain_files() {
        let root = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(&Folders::inside(root.path()).unwrap());
        assert_eq!(store.load().unwrap(), Settings::default());
        fs::write(&store.file, "theme = \"night\"\nlater = 1\n").unwrap();
        let settings = store.load().unwrap();
        assert_eq!((&*settings.theme, settings.editor_size), ("night", 14.0));
        // The user has edited the file since.
        fs::write(&store.file, "theme = \"day\"\nlater = 2\n").unwrap();
        store.change(&settings, &Settings { editor_size: 16.0, ..settings.clone() }).unwrap();
        assert!(fs::read_to_string(&store.file).unwrap().contains("later = 2"));
        let now = store.load().unwrap();
        assert_eq!((&*now.theme, now.editor_size), ("day", 16.0));

        fs::write(&store.file, "theme = \"night\"\nsize =\n").unwrap();
        let error = store.load().unwrap_err().to_string();
        assert!(error.contains("line 2"), "{error}");
        let usual = Settings::default();
        assert!(store.change(&usual, &usual).is_err(), "the user can still repair it");

        assert!(store.themes().is_empty());
        fs::create_dir(store.themes_folder()).unwrap();
        for (name, text) in [("b.toml", "x"), ("a.toml", "y"), ("notes.txt", "z")] {
            fs::write(store.themes_folder().join(name), text).unwrap();
        }
        let names: Vec<_> = store.themes().into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["a", "b"]);
    }
}
