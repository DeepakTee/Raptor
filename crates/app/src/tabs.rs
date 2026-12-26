//! What tabs are and what may happen to them. Holds the rules but does no work
//! itself: the front end does the returned [`Step`]s and reports back, so every
//! rule can be tested without a window.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::Instant,
};

use raptor_store::{Autosave, How, Replaces, SessionState, Stamp, TabState, TextFormat};

use crate::{
    EventKind, FileCommand, FileEvent, KeepText, OpenFile, ProfileId, Restored, SaveProblem,
    SaveText, TabId,
};

/// Finds the text that a tab's editor holds now.
pub type Texts<'a> = &'a dyn Fn(TabId) -> String;

/// One tab.
#[derive(Clone, Debug)]
pub struct Tab {
    /// Its name while the app runs.
    pub id: TabId,
    /// Its file.
    pub path: PathBuf,
    /// The file is one of the app's own.
    pub scratch: bool,
    /// It has changes that are not in the user's file.
    pub unsaved: bool,
    /// The file is not UTF-8, so the tab can only be looked at.
    pub read_only: bool,
    /// The connection it runs on.
    pub profile: Option<ProfileId>,
    /// The schema for names without one.
    pub schema: Option<String>,
    /// The cursor, as a byte offset. Up to date when the session is written.
    pub cursor: usize,
    /// The first line shown.
    pub first_line: usize,
    /// It has a transaction that closing would roll back.
    pub transaction: bool,
    /// A statement runs. Closing the tab would stop it.
    pub running: bool,
    /// Counts the changes.
    version: u64,
    format: TextFormat,
    /// The content of the file that the text is based on.
    stamp: Stamp,
    autosave: Autosave,
    /// Keeping its text has failed, and the user knows.
    failing: bool,
    /// Close it once it is saved.
    closing: bool,
    /// Where Save As is about to write.
    target: Option<PathBuf>,
    /// What the save under way may replace. The user may have agreed to more.
    replaces: Replaces,
    /// What another program has put into the file, if the user was asked.
    seen: Option<Stamp>,
    /// What another version of the app has stored with it.
    state: TabState,
}

/// Something that the front end has to do.
#[derive(Clone, PartialEq)]
pub enum Step {
    /// Send the command, and pass every event of its job to [`Tabs::heard`].
    Send(Box<FileCommand>, Why),
    /// Put this text into the tab's editor, which may be new.
    Load(TabId, String),
    /// The tab is gone.
    Drop(TabId),
    /// Ask for a file name, and pass it to [`Tabs::save_as`].
    AskWhere {
        /// The tab to save.
        tab: TabId,
        /// The folder to begin with.
        folder: Option<PathBuf>,
        /// The name to suggest.
        name: String,
    },
    /// Tell the user.
    Tell(String),
}

/// Why a command was sent.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// To keep the text of this version.
    Keep(TabId, u64),
    /// To save this version.
    Save(TabId, u64),
    /// To show the file as it is now, if the tab still has this version.
    Reload(TabId, u64),
    /// To see whether another program has changed the file.
    Check(TabId),
    /// To open a tab, with what the closed one had.
    Open(Box<TabState>),
    /// To open a new tab that begins with this text.
    Fill(Box<TabState>, String),
    /// To open the scratch file again that was closed last.
    ReopenLast(Box<TabState>),
    /// Because its tab is closed.
    Close,
}

/// A question for the user, about one tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The tab to be closed has changes.
    Unsaved,
    /// The tab to be closed has a transaction.
    Transaction,
    /// The tab to be closed runs a statement.
    Running,
    /// Another program has changed the file, and so has the user.
    Changed,
    /// The file is not the one that was opened, so saving would lose something.
    WouldReplace,
    /// The file can only be written in place.
    FolderNotWritable,
    /// The file is write-protected.
    FileNotWritable,
    /// The file is not UTF-8.
    NotUtf8,
}

/// An answer to an [`Ask`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Choice {
    Save,
    SaveAs,
    SaveInPlace,
    Replace,
    Discard,
    KeepMine,
    LoadFromDisk,
    CloseAnyway,
    LookOnly,
    Cancel,
}

impl Choice {
    /// What the button says.
    pub fn label(self) -> &'static str {
        match self {
            Self::Save => "Save",
            Self::SaveAs => "Save As…",
            Self::SaveInPlace => "Save Anyway",
            Self::Replace => "Replace It",
            Self::Discard => "Don't Save",
            Self::KeepMine => "Keep My Version",
            Self::LoadFromDisk => "Load From Disk",
            Self::CloseAnyway => "Close Anyway",
            Self::LookOnly => "Just Look",
            Self::Cancel => "Cancel",
        }
    }
}

impl Ask {
    /// The question, for a tab with this name.
    pub fn text(self, name: &str) -> String {
        match self {
            Self::Unsaved => format!("Save the changes to {name}?"),
            Self::Transaction => {
                format!("{name} has an open transaction. Closing the tab undoes its changes.")
            }
            Self::Running => {
                format!("{name} is still running a statement. Closing the tab stops it.")
            }
            Self::Changed => format!(
                "Another program has changed {name}, and you have changes that are not saved."
            ),
            Self::WouldReplace => {
                format!("Another program has changed or deleted {name}. Saving replaces that.")
            }
            Self::FolderNotWritable => format!(
                "{name} cannot be saved the safe way, because its folder is write-protected. \
                 If the computer stops while saving, the file may be damaged."
            ),
            Self::FileNotWritable => format!("{name} is write-protected."),
            Self::NotUtf8 => format!(
                "{name} is not UTF-8 text, so it can only be looked at. Save a copy to change it."
            ),
        }
    }

    /// The answers. The first is what Enter means, the last what Escape means.
    pub fn choices(self) -> &'static [Choice] {
        match self {
            Self::Unsaved => &[Choice::Save, Choice::Discard, Choice::Cancel],
            Self::Transaction | Self::Running => &[Choice::Cancel, Choice::CloseAnyway],
            Self::Changed => &[Choice::KeepMine, Choice::LoadFromDisk],
            Self::WouldReplace => {
                &[Choice::SaveAs, Choice::Replace, Choice::LoadFromDisk, Choice::Cancel]
            }
            Self::FolderNotWritable => &[Choice::SaveAs, Choice::SaveInPlace, Choice::Cancel],
            Self::FileNotWritable => &[Choice::SaveAs, Choice::Cancel],
            Self::NotUtf8 => &[Choice::SaveAs, Choice::LookOnly],
        }
    }

    /// The answer of someone who only wants the question to go away.
    pub fn dismissal(self) -> Choice {
        match self {
            // Loses nothing.
            Self::Changed => Choice::KeepMine,
            Self::NotUtf8 => Choice::LookOnly,
            _ => Choice::Cancel,
        }
    }
}

/// A tab that was closed since the app was started.
#[derive(Clone, Debug)]
struct Closed {
    scratch: bool,
    state: TabState,
}

/// The tabs of a window. After the steps of [`restore`](Self::restore) are done
/// there is always at least one.
#[derive(Debug, Default)]
pub struct Tabs {
    tabs: Vec<Tab>,
    active: usize,
    next: u64,
    questions: VecDeque<(TabId, Ask)>,
    /// To be closed once the question about the one before is answered.
    to_close: VecDeque<TabId>,
    closed: Vec<Closed>,
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

impl Tabs {
    /// The tabs of the last time.
    pub fn restore(restored: &Restored, now: Instant) -> (Self, Vec<Step>) {
        let mut this = Self::default();
        let mut steps = Vec::new();
        for (file, state) in restored.files.iter().zip(&restored.session.tabs) {
            let id = this.add(file, state.clone(), now);
            steps.push(Step::Load(id, file.text.clone()));
        }
        this.active = restored.session.active.min(this.tabs.len().saturating_sub(1));
        if !restored.missing.is_empty() {
            let names: Vec<_> = restored.missing.iter().map(|path| file_name(path)).collect();
            steps.push(Step::Tell(format!("These files are gone: {}.", names.join(", "))));
        }
        if this.tabs.is_empty() {
            steps.extend(this.new_tab());
        }
        (this, steps)
    }

    /// The tabs, from left to right.
    pub fn all(&self) -> &[Tab] {
        &self.tabs
    }

    /// The tab in front.
    pub fn active(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    /// One tab, if it is still there.
    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn place(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// What the tab is called: its file, and the folder if another has that name.
    pub fn title(&self, id: TabId) -> String {
        let Some(tab) = self.get(id) else { return String::new() };
        let name = file_name(&tab.path);
        let twin = self.tabs.iter().any(|t| t.id != id && file_name(&t.path) == name);
        match tab.path.parent().filter(|_| twin && !tab.scratch) {
            Some(folder) => format!("{name} ({})", file_name(folder)),
            None => name,
        }
    }

    /// The question to ask now, if there is one.
    pub fn question(&self) -> Option<(TabId, Ask)> {
        self.questions.front().copied()
    }

    fn ask(&mut self, tab: TabId, ask: Ask) {
        if !self.questions.contains(&(tab, ask)) {
            self.questions.push_back((tab, ask));
        }
    }

    fn add(&mut self, file: &OpenFile, state: TabState, now: Instant) -> TabId {
        self.next += 1;
        let id = TabId(self.next);
        let mut tab = Tab {
            id,
            path: file.path.clone(),
            scratch: file.scratch,
            unsaved: file.unsaved,
            read_only: file.converted,
            profile: state.profile.clone().map(ProfileId),
            schema: state.schema.clone(),
            cursor: state.cursor.min(file.text.len()),
            first_line: state.first_line,
            transaction: false,
            running: false,
            version: 0,
            format: file.format,
            stamp: file.stamp,
            autosave: Autosave::default(),
            failing: false,
            closing: false,
            target: None,
            replaces: Replaces::Only(file.stamp),
            seen: None,
            state,
        };
        if file.unsaved {
            // Its backup may belong to a content that is not there any more.
            tab.autosave.changed(now);
        }
        self.tabs.push(tab);
        id
    }

    // Moving between tabs

    /// Brings a tab to the front.
    pub fn select(&mut self, id: TabId) -> Vec<Step> {
        let Some(place) = self.place(id) else { return Vec::new() };
        self.active = place;
        self.check(id).into_iter().collect()
    }

    /// Brings the next tab to the front, or the one before. Goes round.
    pub fn step(&mut self, forward: bool) -> Vec<Step> {
        let count = self.tabs.len();
        if count == 0 {
            return Vec::new();
        }
        let place = (self.active + if forward { 1 } else { count - 1 }) % count;
        self.select(self.tabs[place].id)
    }

    /// Moves a tab to the place of another.
    pub fn move_to(&mut self, id: TabId, target: TabId) {
        let front = self.active().map(|tab| tab.id);
        if let (Some(from), Some(to)) = (self.place(id), self.place(target)) {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to, tab);
            self.active = front.and_then(|id| self.place(id)).unwrap_or_default();
        }
    }

    // Opening

    /// Opens an empty scratch tab with the connection of the tab in front.
    pub fn new_tab(&self) -> Vec<Step> {
        let front = self.active();
        let state = TabState {
            profile: front.and_then(|tab| tab.profile.as_ref()).map(|profile| profile.0.clone()),
            schema: front.and_then(|tab| tab.schema.clone()),
            ..TabState::default()
        };
        vec![Step::Send(Box::new(FileCommand::NewScratch), Why::Open(Box::new(state)))]
    }

    /// Opens a scratch tab with a text.
    pub fn new_tab_with(
        &self,
        text: String,
        profile: Option<ProfileId>,
        schema: Option<String>,
    ) -> Vec<Step> {
        let state =
            TabState { profile: profile.map(|profile| profile.0), schema, ..TabState::default() };
        let why = Why::Fill(Box::new(state), text);
        vec![Step::Send(Box::new(FileCommand::NewScratch), why)]
    }

    /// Opens files of the user, or brings their tabs to the front.
    pub fn open(&self, files: &[PathBuf]) -> Vec<Step> {
        let front = self.active();
        let open = |path: &PathBuf| {
            let state = TabState {
                file: path.clone(),
                profile: front.and_then(|tab| tab.profile.as_ref()).map(|p| p.0.clone()),
                schema: front.and_then(|tab| tab.schema.clone()),
                ..TabState::default()
            };
            self.open_with(path, state)
        };
        files.iter().map(open).collect()
    }

    fn open_with(&self, path: &Path, state: TabState) -> Step {
        let tabs = self.tabs.iter().map(|tab| tab.path.clone()).collect();
        let command = FileCommand::Open { path: path.into(), tabs };
        Step::Send(Box::new(command), Why::Open(Box::new(state)))
    }

    /// Opens the tab again that was closed last, also before the last start.
    pub fn reopen(&mut self) -> Vec<Step> {
        match self.closed.pop() {
            Some(Closed { scratch: false, state }) => {
                vec![self.open_with(&state.file.clone(), state)]
            }
            last => {
                let state = last.map(|closed| closed.state).unwrap_or_default();
                let why = Why::ReopenLast(Box::new(state));
                vec![Step::Send(Box::new(FileCommand::ListClosed), why)]
            }
        }
    }

    /// Opens one of the closed scratch files.
    pub fn reopen_scratch(&self, path: PathBuf) -> Vec<Step> {
        let why = Why::Open(Box::default());
        vec![Step::Send(Box::new(FileCommand::Reopen(path)), why)]
    }

    // Text

    /// The user has changed a tab's text.
    pub fn changed(&mut self, id: TabId, now: Instant) {
        if let Some(tab) = self.get_mut(id) {
            tab.version += 1;
            tab.unsaved = !tab.scratch;
            tab.autosave.changed(now);
        }
    }

    /// When to call [`keep`](Self::keep) next.
    pub fn due(&self) -> Option<Instant> {
        self.tabs.iter().filter_map(|tab| tab.autosave.due()).min()
    }

    /// Writes the texts whose time has come.
    pub fn keep(&mut self, now: Instant, texts: Texts<'_>) -> Vec<Step> {
        let due = self.tabs.iter_mut().filter_map(|tab| {
            let due = tab.autosave.take(now);
            due.then(|| keep(tab, texts))
        });
        due.collect()
    }

    /// Writes every text that is not written, because the app is about to end.
    pub fn keep_all(&mut self, texts: Texts<'_>) -> Vec<Step> {
        let waiting = self.tabs.iter_mut().filter(|tab| tab.autosave.is_waiting());
        waiting
            .map(|tab| {
                tab.autosave.written();
                keep(tab, texts)
            })
            .collect()
    }

    /// Saves a tab, or asks where.
    pub fn save(&mut self, id: TabId, texts: Texts<'_>) -> Vec<Step> {
        let Some(tab) = self.get(id) else { return Vec::new() };
        if tab.scratch || tab.read_only {
            return self.ask_where(id);
        }
        let replaces = Replaces::Only(tab.stamp);
        if let Some(tab) = self.get_mut(id) {
            tab.target = None;
        }
        self.write(id, replaces, How::Safely, texts)
    }

    /// Asks for another file for a tab.
    pub fn ask_where(&self, id: TabId) -> Vec<Step> {
        let Some(tab) = self.get(id) else { return Vec::new() };
        let folder = tab.path.parent().filter(|_| !tab.scratch).map(Into::into);
        vec![Step::AskWhere { tab: id, folder, name: file_name(&tab.path) }]
    }

    /// Saves a tab to a file that the user has chosen, and points it there.
    /// `None` if the user has not chosen one.
    pub fn save_as(&mut self, id: TabId, path: Option<PathBuf>, texts: Texts<'_>) -> Vec<Step> {
        let Some(path) = path else {
            self.stop_closing(id);
            return Vec::new();
        };
        if let Some(tab) = self.get_mut(id) {
            tab.target = Some(path);
        }
        // The system's panel has asked already whether to replace a file.
        self.write(id, Replaces::Anything, How::Safely, texts)
    }

    fn write(&mut self, id: TabId, replaces: Replaces, how: How, texts: Texts<'_>) -> Vec<Step> {
        let Some(tab) = self.get_mut(id) else { return Vec::new() };
        tab.replaces = replaces;
        let Some(tab) = self.get(id) else { return Vec::new() };
        let others = self.tabs.iter().filter(|other| other.id != id);
        let request = SaveText {
            from: tab.path.clone(),
            path: tab.target.clone().unwrap_or_else(|| tab.path.clone()),
            text: texts(id),
            format: tab.format,
            replaces: if tab.target.is_some() { Replaces::Anything } else { replaces },
            how,
            others: others.map(|other| other.path.clone()).collect(),
        };
        vec![Step::Send(Box::new(FileCommand::Save(request)), Why::Save(id, tab.version))]
    }

    // Changes by other programs

    fn check(&self, id: TabId) -> Option<Step> {
        let tab = self.get(id).filter(|tab| !tab.scratch)?;
        Some(Step::Send(Box::new(FileCommand::Check(tab.path.clone())), Why::Check(id)))
    }

    /// Looks for changes by other programs, such as when the window comes to the
    /// front again.
    pub fn check_all(&self) -> Vec<Step> {
        self.tabs.iter().filter_map(|tab| self.check(tab.id)).collect()
    }

    fn checked(&mut self, id: TabId, found: Option<Stamp>, now: Instant) -> Vec<Step> {
        let Some(tab) = self.get_mut(id) else { return Vec::new() };
        if found == Some(tab.stamp) {
            return Vec::new();
        }
        match found {
            Some(_) if !tab.unsaved => return self.load_again(id),
            Some(stamp) => {
                tab.seen = Some(stamp);
                self.ask(id, Ask::Changed);
            }
            // Deleted. Nothing else has the text now.
            None if !tab.unsaved => {
                tab.unsaved = true;
                tab.autosave.changed(now);
                let name = file_name(&tab.path);
                return vec![Step::Tell(format!("{name} was deleted. Save it to keep it."))];
            }
            None => {}
        }
        Vec::new()
    }

    fn load_again(&self, id: TabId) -> Vec<Step> {
        let Some(tab) = self.get(id) else { return Vec::new() };
        let mut steps = Vec::new();
        if tab.unsaved {
            // Else the backup would be opened instead of the file.
            let command = FileCommand::Close(tab.path.clone());
            steps.push(Step::Send(Box::new(command), Why::Close));
        }
        let command = FileCommand::Open { path: tab.path.clone(), tabs: Vec::new() };
        steps.push(Step::Send(Box::new(command), Why::Reload(id, tab.version)));
        steps
    }

    // Closing

    /// Closes a tab, or asks first.
    pub fn close(&mut self, id: TabId, texts: Texts<'_>) -> Vec<Step> {
        let Some(tab) = self.get(id) else { return self.close_next(texts) };
        if tab.transaction || tab.running {
            self.ask(id, if tab.transaction { Ask::Transaction } else { Ask::Running });
            Vec::new()
        } else {
            self.close_text(id, texts)
        }
    }

    fn close_text(&mut self, id: TabId, texts: Texts<'_>) -> Vec<Step> {
        // A scratch file that cannot be written would be closed without its text.
        if self.get(id).is_some_and(|tab| tab.unsaved || tab.failing) {
            self.ask(id, Ask::Unsaved);
            return Vec::new();
        }
        self.remove(id, texts)
    }

    /// Closes every tab but this one. Asks about one after the other.
    pub fn close_others(&mut self, id: TabId, texts: Texts<'_>) -> Vec<Step> {
        self.to_close = self.tabs.iter().map(|tab| tab.id).filter(|other| *other != id).collect();
        self.close_next(texts)
    }

    fn close_next(&mut self, texts: Texts<'_>) -> Vec<Step> {
        match self.to_close.pop_front() {
            Some(id) => self.close(id, texts),
            None => Vec::new(),
        }
    }

    fn stop_closing(&mut self, id: TabId) {
        self.to_close.clear();
        if let Some(tab) = self.get_mut(id) {
            tab.closing = false;
            tab.target = None;
        }
    }

    fn remove(&mut self, id: TabId, texts: Texts<'_>) -> Vec<Step> {
        let Some(place) = self.place(id) else { return Vec::new() };
        let mut steps = Vec::new();
        let text = texts(id);
        let mut tab = self.tabs.remove(place);
        if tab.scratch && tab.autosave.is_waiting() {
            // The closed list gets what was typed last, too.
            steps.push(keep_text(&tab, text.clone()));
        }
        let command = FileCommand::Close(tab.path.clone());
        steps.push(Step::Send(Box::new(command), Why::Close));
        steps.push(Step::Drop(id));
        // An empty scratch file is deleted, not closed.
        if !tab.scratch || !text.is_empty() {
            let state = state(&mut tab);
            self.closed.push(Closed { scratch: tab.scratch, state });
        }
        self.questions.retain(|(tab, _)| *tab != id);
        if self.tabs.is_empty() {
            let (profile, schema) = (tab.state.profile, tab.state.schema);
            let state = TabState { profile, schema, ..TabState::default() };
            let why = Why::Open(Box::new(state));
            steps.push(Step::Send(Box::new(FileCommand::NewScratch), why));
        }
        if place < self.active || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        steps.extend(self.close_next(texts));
        steps
    }

    // What the user and the service say

    /// The user has answered the question.
    pub fn answer(&mut self, choice: Choice, now: Instant, texts: Texts<'_>) -> Vec<Step> {
        let Some((id, ask)) = self.questions.pop_front() else { return Vec::new() };
        match choice {
            Choice::Save => {
                if let Some(tab) = self.get_mut(id) {
                    tab.closing = true;
                }
                self.save(id, texts)
            }
            Choice::SaveAs => self.ask_where(id),
            Choice::SaveInPlace => match self.get(id).map(|tab| tab.replaces) {
                Some(replaces) => self.write(id, replaces, How::InPlace, texts),
                None => Vec::new(),
            },
            Choice::Replace => self.write(id, Replaces::Anything, How::Safely, texts),
            Choice::Discard => self.remove(id, texts),
            Choice::KeepMine => {
                if let Some(tab) = self.get_mut(id)
                    && let Some(seen) = tab.seen.take()
                {
                    // Saving may replace what the user knows of.
                    tab.stamp = seen;
                    tab.autosave.changed(now);
                }
                Vec::new()
            }
            Choice::LookOnly => Vec::new(),
            Choice::LoadFromDisk => {
                self.stop_closing(id);
                self.load_again(id)
            }
            Choice::CloseAnyway => self.close_text(id, texts),
            Choice::Cancel => {
                debug_assert!(ask.choices().contains(&Choice::Cancel));
                self.stop_closing(id);
                Vec::new()
            }
        }
    }

    /// An event of a job that was sent for a [`Step`].
    pub fn heard(
        &mut self,
        why: &Why,
        event: EventKind,
        now: Instant,
        texts: Texts<'_>,
    ) -> Vec<Step> {
        match (why, event) {
            (Why::Open(state), EventKind::File(FileEvent::Opened(file))) => {
                // It was asked for twice.
                if let Some(tab) = self.tabs.iter().find(|tab| tab.path == file.path) {
                    return self.select(tab.id);
                }
                let state = TabState::clone(state);
                let id = self.add(&file, state, now);
                self.active = self.tabs.len() - 1;
                if file.converted {
                    self.ask(id, Ask::NotUtf8);
                }
                vec![Step::Load(id, file.text)]
            }
            (Why::Fill(state, text), EventKind::File(FileEvent::Opened(file))) => {
                let id = self.add(&file, TabState::clone(state), now);
                self.active = self.tabs.len() - 1;
                // The file is still empty.
                self.changed(id, now);
                vec![Step::Load(id, text.clone())]
            }
            (_, EventKind::File(FileEvent::AlreadyOpen(path))) => {
                let id = self.tabs.iter().find(|tab| tab.path == path).map(|tab| tab.id);
                id.map(|id| self.select(id)).unwrap_or_default()
            }
            (Why::ReopenLast(state), EventKind::File(FileEvent::Closed(list))) => {
                match list.into_iter().next() {
                    Some(last) => vec![Step::Send(
                        Box::new(FileCommand::Reopen(last.path)),
                        Why::Open(state.clone()),
                    )],
                    None => vec![Step::Tell("No tab was closed.".into())],
                }
            }
            (Why::Reload(id, version), EventKind::File(FileEvent::Opened(file))) => {
                let Some(tab) = self.get_mut(*id) else { return Vec::new() };
                if tab.version != *version {
                    // The user was faster.
                    tab.seen = Some(file.stamp);
                    self.ask(*id, Ask::Changed);
                    return Vec::new();
                }
                (tab.format, tab.stamp, tab.unsaved) = (file.format, file.stamp, false);
                tab.read_only = file.converted;
                tab.autosave.written();
                vec![Step::Load(*id, file.text)]
            }
            (Why::Reload(id, _), EventKind::Failed(error)) => {
                // The text here may be the only one, and its backup is gone.
                if let Some(tab) = self.get_mut(*id).filter(|tab| tab.unsaved) {
                    tab.autosave.changed(now);
                }
                vec![Step::Tell(error.to_string())]
            }
            (Why::Check(id), EventKind::File(FileEvent::Checked { stamp, .. })) => {
                self.checked(*id, stamp, now)
            }
            (Why::Save(id, version), EventKind::File(FileEvent::Saved { path, stamp })) => {
                self.saved(*id, *version, path, stamp, now, texts)
            }
            (Why::Save(id, _), EventKind::File(FileEvent::NotSaved { problem, .. })) => {
                let ask = match problem {
                    SaveProblem::ChangedOutside => Ask::WouldReplace,
                    SaveProblem::FolderNotWritable => Ask::FolderNotWritable,
                    SaveProblem::FileNotWritable => Ask::FileNotWritable,
                    SaveProblem::OpenElsewhere => {
                        self.stop_closing(*id);
                        let text = "This file is open in another tab. Close that tab first.";
                        return vec![Step::Tell(text.into())];
                    }
                };
                self.ask(*id, ask);
                Vec::new()
            }
            (Why::Keep(id, _), EventKind::Finished { .. }) => {
                if let Some(tab) = self.get_mut(*id) {
                    tab.failing = false;
                }
                Vec::new()
            }
            (Why::Keep(id, _), EventKind::Failed(error)) => {
                let Some(tab) = self.get_mut(*id) else {
                    return vec![Step::Tell(error.to_string())];
                };
                // Tries again, but says it only once.
                tab.autosave.changed(now);
                if std::mem::replace(&mut tab.failing, true) {
                    return Vec::new();
                }
                let name = file_name(&tab.path);
                vec![Step::Tell(format!("The text of {name} cannot be kept. {error}"))]
            }
            // Only a hint, and the file may be on a disk that is asleep.
            (Why::Check(_), EventKind::Failed(_)) => Vec::new(),
            (Why::Save(id, _), EventKind::Failed(error)) => {
                self.stop_closing(*id);
                vec![Step::Tell(error.to_string())]
            }
            (Why::Open(state), EventKind::Failed(error)) if !state.file.as_os_str().is_empty() => {
                vec![Step::Tell(format!("{}: {error}", file_name(&state.file)))]
            }
            (_, EventKind::Failed(error)) => vec![Step::Tell(error.to_string())],
            _ => Vec::new(),
        }
    }

    fn saved(
        &mut self,
        id: TabId,
        version: u64,
        path: PathBuf,
        stamp: Stamp,
        now: Instant,
        texts: Texts<'_>,
    ) -> Vec<Step> {
        let Some(tab) = self.get_mut(id) else { return Vec::new() };
        (tab.path, tab.stamp, tab.target) = (path, stamp, None);
        tab.failing = false;
        (tab.scratch, tab.read_only) = (false, false);
        tab.unsaved = tab.version != version;
        if tab.unsaved {
            // Saving has removed the backup, which had what was typed since.
            tab.autosave.changed(now);
        } else {
            tab.autosave.written();
        }
        if std::mem::take(&mut tab.closing) { self.close_text(id, texts) } else { Vec::new() }
    }

    // The session

    /// Chooses a tab's connection and schema.
    pub fn connect(&mut self, id: TabId, profile: Option<ProfileId>, schema: Option<String>) {
        if let Some(tab) = self.get_mut(id) {
            (tab.profile, tab.schema) = (profile, schema);
        }
    }

    /// Where a tab's cursor is, and which line is at the top.
    pub fn put_cursor(&mut self, id: TabId, cursor: usize, first_line: usize) {
        if let Some(tab) = self.get_mut(id) {
            (tab.cursor, tab.first_line) = (cursor, first_line);
        }
    }

    /// Whether a tab has a transaction that closing it would undo.
    pub fn set_transaction(&mut self, id: TabId, open: bool) {
        if let Some(tab) = self.get_mut(id) {
            tab.transaction = open;
        }
    }

    /// Whether a tab runs something that closing it would stop.
    pub fn set_running(&mut self, id: TabId, running: bool) {
        if let Some(tab) = self.get_mut(id) {
            tab.running = running;
        }
    }

    /// Writes the tabs into a session.
    pub fn store(&mut self, session: &mut SessionState) {
        session.tabs = self.tabs.iter_mut().map(state).collect();
        session.active = self.active;
    }
}

/// What to remember of a tab.
fn state(tab: &mut Tab) -> TabState {
    tab.state.file.clone_from(&tab.path);
    (tab.state.cursor, tab.state.first_line) = (tab.cursor, tab.first_line);
    tab.state.profile = tab.profile.as_ref().map(|profile| profile.0.clone());
    tab.state.schema.clone_from(&tab.schema);
    tab.state.clone()
}

fn keep(tab: &mut Tab, texts: Texts<'_>) -> Step {
    keep_text(tab, texts(tab.id))
}

fn keep_text(tab: &Tab, text: String) -> Step {
    let keep = KeepText { path: tab.path.clone(), text, format: tab.format, based_on: tab.stamp };
    Step::Send(Box::new(FileCommand::Keep(keep)), Why::Keep(tab.id, tab.version))
}
