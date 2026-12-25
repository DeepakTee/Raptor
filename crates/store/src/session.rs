//! What was open when the app was last used.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Folders, StoreError, files};

const VERSION: u32 = 1;

/// Tabs and layout. Holds no text, no results and no secrets.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionState {
    /// The version of the format. Saving sets it.
    pub version: u32,
    /// The tabs, from left to right.
    pub tabs: Vec<TabState>,
    /// The tab in front.
    pub active: usize,
    /// Where the window was.
    pub window: Option<WindowPlace>,
    /// The width of the schema tree.
    pub tree_width: Option<f32>,
    /// The height of the results.
    pub results_height: Option<f32>,
    /// The schema tree is hidden.
    pub tree_hidden: bool,
    /// Fields of another version of the app.
    #[serde(flatten)]
    pub unknown: Map<String, Value>,
}

/// One tab.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabState {
    /// Its file, scratch or the user's.
    pub file: PathBuf,
    /// The cursor, as a byte offset.
    pub cursor: usize,
    /// The first line shown.
    pub first_line: usize,
    /// The profile's id.
    pub profile: Option<String>,
    /// The default schema.
    pub schema: Option<String>,
    /// Fields of another version of the app.
    #[serde(flatten)]
    pub unknown: Map<String, Value>,
}

/// A window's place on the desktop, in points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    /// Distance from the left.
    pub x: f32,
    /// Distance from the top.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// The session file and the one before it.
#[derive(Clone, Debug)]
pub struct SessionStore {
    current: PathBuf,
    previous: PathBuf,
}

impl SessionStore {
    /// Uses the app's data folder.
    pub fn new(folders: &Folders) -> Self {
        Self {
            current: folders.data.join("session.json"),
            previous: folders.data.join("session.previous.json"),
        }
    }

    /// The last session, or the one before it if that cannot be read. `None` if
    /// there is neither. The scratch files are still there in any case.
    pub fn load(&self) -> Option<SessionState> {
        [&self.current, &self.previous].into_iter().find_map(|path| {
            let state = files::read(path).ok()??;
            serde_json::from_slice(&state).ok().filter(|s: &SessionState| s.version == VERSION)
        })
    }

    /// Writes the session, and keeps the last one that made sense.
    pub fn save(&self, state: &SessionState) -> Result<(), StoreError> {
        let state = SessionState { version: VERSION, ..state.clone() };
        let bytes = serde_json::to_vec_pretty(&state)
            .map_err(|_| StoreError::Damaged("The session cannot be written.".into()))?;
        if let Some(old) = files::read(&self.current)? {
            if old == bytes {
                return Ok(());
            }
            if serde_json::from_slice::<SessionState>(&old).is_ok() {
                files::replace(&self.previous, &old)?;
            }
        }
        Ok(files::replace(&self.current, &bytes)?)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_damaged_session_falls_back_to_the_one_before() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(&Folders::inside(root.path()).unwrap());
        assert_eq!(store.load(), None);
        let state = |cursor| SessionState {
            tabs: vec![TabState { file: "/a.sql".into(), cursor, ..TabState::default() }],
            window: Some(WindowPlace { x: 1.0, y: 2.0, width: 800.0, height: 600.0 }),
            ..SessionState::default()
        };
        store.save(&state(1)).unwrap();
        store.save(&state(2)).unwrap();
        assert_eq!(store.load().unwrap().tabs, state(2).tabs);
        for damage in ["", "{\"version\":1,\"tabs\":[{", "{\"version\":99}", "nonsense"] {
            fs::write(&store.current, damage).unwrap();
            assert_eq!(store.load().unwrap().tabs, state(1).tabs, "{damage}");
        }
        // Saving does not push the good one out with the damaged one.
        store.save(&state(3)).unwrap();
        fs::write(&store.current, "x").unwrap();
        assert_eq!(store.load().unwrap().tabs, state(1).tabs);
        fs::write(&store.previous, "x").unwrap();
        assert_eq!(store.load(), None);
    }

    #[test]
    fn unknown_fields_survive() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(&Folders::inside(root.path()).unwrap());
        let text = r#"{"version":1,"split":2,"tabs":[{"file":"/a","pinned":true}]}"#;
        fs::write(&store.current, text).unwrap();
        let state = store.load().unwrap();
        store.save(&SessionState { active: 1, ..state }).unwrap();
        let text = fs::read_to_string(&store.current).unwrap();
        assert!(text.contains("\"split\": 2") && text.contains("\"pinned\": true"), "{text}");
    }
}
