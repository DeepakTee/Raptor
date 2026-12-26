//! Tabs' text, the user's files, the session and the settings (FIL-1 to FIL-6).

use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    time::SystemTime,
};

use raptor_store::{
    Backup, ClosedScratch, Document, How, OpenError, Replaces, SaveError, SessionState, Settings,
    Stamp, TabState, TextFormat, ThemeFile, same_file, save,
};
use serde::{Deserialize, Serialize};

use crate::{
    EventKind, JobId, ServiceError,
    core::{Core, Files},
};

/// What a front end can ask for around files. These run in the order they were
/// sent, and nothing else can hold them up.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum FileCommand {
    /// Read everything that is needed at launch.
    Restore,
    /// Make an empty scratch file.
    NewScratch,
    /// Open one of the user's files.
    Open {
        /// The file.
        path: PathBuf,
        /// The files that are open. If this is one of them under another name,
        /// the answer is `AlreadyOpen`.
        tabs: Vec<PathBuf>,
    },
    /// Keep a tab's text in case the app stops: in its scratch file, or as a
    /// backup beside the user's file, which stays as it is.
    Keep(KeepText),
    /// Write one of the user's files, because the user said so.
    Save(SaveText),
    /// A tab was closed. Moves a scratch file to the closed ones, and gives up
    /// unsaved changes to the user's file.
    Close(PathBuf),
    /// List the closed scratch files.
    ListClosed,
    /// Open a closed scratch file again.
    Reopen(PathBuf),
    /// Say what a file holds now, to notice changes by other programs.
    Check(PathBuf),
    /// Remember the tabs and the layout.
    SaveSession(Box<SessionState>),
    /// Write what differs between two settings, and leave the rest of the file.
    SaveSettings {
        /// Before the change.
        old: Box<Settings>,
        /// After it.
        new: Box<Settings>,
    },
    /// Read the settings and themes again.
    ReadSettings,
}

/// A tab's text, to be kept.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct KeepText {
    /// The tab's file.
    pub path: PathBuf,
    /// Its text.
    pub text: String,
    /// How the user's file is written.
    pub format: TextFormat,
    /// The content of the user's file that the changes were made to.
    pub based_on: Stamp,
}

/// A text for one of the user's files.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveText {
    /// The tab's file so far. If it is another one than `path`, this is a Save
    /// As, and a scratch file goes away once the new file is safe.
    pub from: PathBuf,
    /// Where to write.
    pub path: PathBuf,
    /// The text.
    pub text: String,
    /// How to write it.
    pub format: TextFormat,
    /// What it may replace.
    pub replaces: Replaces,
    /// How to replace it.
    pub how: How,
    /// The files of the other tabs. It must not be one of them.
    pub others: Vec<PathBuf>,
}

/// What happened to files.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum FileEvent {
    /// The answer to `Restore`.
    Restored(Box<Restored>),
    /// A file to show in a tab.
    Opened(OpenFile),
    /// The file is open already. This is the name that its tab has.
    AlreadyOpen(PathBuf),
    /// A file is saved.
    Saved {
        /// The file.
        path: PathBuf,
        /// What it holds now.
        stamp: Stamp,
    },
    /// A file is as it was, and the user must decide.
    NotSaved {
        /// The file.
        path: PathBuf,
        /// Why.
        problem: SaveProblem,
    },
    /// The answer to `ListClosed`, latest first.
    Closed(Vec<ClosedScratch>),
    /// The answer to `Check`. `None` if the file is gone.
    Checked {
        /// The file.
        path: PathBuf,
        /// What it holds now.
        stamp: Option<Stamp>,
    },
    /// The answer to `ReadSettings`.
    Settings(Box<ReadSettings>),
}

/// The settings and themes as they are on the disk.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReadSettings {
    /// The settings. The usual ones if they cannot be read.
    pub settings: Settings,
    /// Why they cannot be read, for the user.
    pub problem: Option<String>,
    /// The user's theme files.
    pub themes: Vec<ThemeFile>,
}

/// Everything from the last time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Restored {
    /// Settings and themes.
    pub settings: ReadSettings,
    /// Tabs and layout. The tabs are exactly those in `files`.
    pub session: SessionState,
    /// The files of the tabs, in the same order.
    pub files: Vec<OpenFile>,
    /// The user's files that were open and cannot be read any more.
    pub missing: Vec<PathBuf>,
}

/// A file as a tab needs it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenFile {
    /// Where it is.
    pub path: PathBuf,
    /// It is one of the app's own, which the user has not saved anywhere.
    pub scratch: bool,
    /// Its text, with unsaved changes from the last time.
    pub text: String,
    /// How it is written.
    pub format: TextFormat,
    /// The content of the file that the text is based on.
    pub stamp: Stamp,
    /// The text has changes that are not in the file.
    pub unsaved: bool,
    /// It is not UTF-8. Show it read-only and offer a copy.
    pub converted: bool,
}

impl fmt::Debug for OpenFile {
    /// Leaves out names and text (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenFile")
            .field("scratch", &self.scratch)
            .field("unsaved", &self.unsaved)
            .field("converted", &self.converted)
            .finish_non_exhaustive()
    }
}

/// Why a file was not saved, where the user can do something about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveProblem {
    /// Another program has changed or deleted it. Keep which one?
    ChangedOutside,
    /// It can only be written in place, where a crash would damage it.
    FolderNotWritable,
    /// It is write-protected. Save it elsewhere?
    FileNotWritable,
    /// Another tab has it.
    OpenElsewhere,
}

fn damaged(error: impl fmt::Display) -> ServiceError {
    ServiceError::Files(error.to_string())
}

fn io(error: std::io::Error) -> ServiceError {
    damaged(raptor_store::StoreError::from(error))
}

impl Files {
    fn read_settings(&self) -> ReadSettings {
        let (settings, problem) = match self.settings.load() {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(error.to_string())),
        };
        ReadSettings { settings, problem, themes: self.settings.themes() }
    }

    fn open(&self, path: &Path, backup: Option<&Backup>) -> Result<OpenFile, OpenError> {
        let scratch = self.scratch.owns(path);
        if let Some(backup) = backup {
            // The file itself may be gone or changed. Saving finds that out.
            let current = Stamp::of(&backup.format.encode(&backup.text));
            return Ok(OpenFile {
                path: path.into(),
                scratch,
                text: backup.text.clone(),
                format: backup.format,
                stamp: backup.based_on,
                unsaved: current != backup.based_on,
                converted: false,
            });
        }
        let Document { text, format, stamp, converted } = Document::open(path)?;
        Ok(OpenFile { path: path.into(), scratch, text, format, stamp, unsaved: false, converted })
    }

    /// Whatever the session file says, no text that exists is left out.
    fn restore(&self) -> Result<Restored, ServiceError> {
        let mut session = self.session.load().unwrap_or_default();
        let backups = self.scratch.backups().map_err(io)?;
        let backups: HashMap<_, _> = backups.iter().map(|b| (b.file.clone(), b)).collect();
        let front = session.tabs.get(session.active).map(|tab| tab.file.clone());
        let known =
            |session: &SessionState, path: &Path| session.tabs.iter().any(|t| t.file == path);
        let mut others = self.scratch.list().map_err(io)?;
        let mut unsaved: Vec<_> = backups.keys().cloned().collect();
        unsaved.sort();
        others.append(&mut unsaved);
        for file in others {
            if !known(&session, &file) {
                session.tabs.push(TabState { file, ..TabState::default() });
            }
        }
        let (mut files, mut missing) = (Vec::new(), Vec::new());
        session.tabs.retain(|tab| match self.open(&tab.file, backups.get(&tab.file).copied()) {
            Ok(file) => {
                files.push(file);
                true
            }
            Err(_) => {
                if !self.scratch.owns(&tab.file) {
                    missing.push(tab.file.clone());
                }
                false
            }
        });
        let place = session.tabs.iter().position(|tab| Some(&tab.file) == front.as_ref());
        session.active = place.unwrap_or(session.active.min(files.len().saturating_sub(1)));
        Ok(Restored { settings: self.read_settings(), session, files, missing })
    }

    fn keep(&self, keep: KeepText) -> std::io::Result<()> {
        let KeepText { path, text, format, based_on } = keep;
        if self.scratch.owns(&path) {
            return self.scratch.write(&path, &text);
        }
        self.scratch.back_up(&Backup { file: path, text, format, based_on })
    }

    fn save(&self, request: SaveText) -> Result<FileEvent, ServiceError> {
        let SaveText { from, path, text, format, replaces, how, others } = request;
        if others.iter().any(|other| same_file(other, &path)) {
            let problem = SaveProblem::OpenElsewhere;
            return Ok(FileEvent::NotSaved { path, problem });
        }
        if self.scratch.owns(&path) {
            return Err(damaged("This folder is for unsaved queries. Choose another one."));
        }
        if how == How::InPlace {
            // A crash in the middle would damage the file.
            let based_on = Stamp::of(b"");
            let backup = Backup { file: path.clone(), text: text.clone(), format, based_on };
            self.scratch.back_up(&backup).map_err(io)?;
        }
        let problem = match save(&path, &text, format, replaces, how) {
            Ok(stamp) => {
                // The text is safe now, so what is left over does no harm.
                let _ = self.scratch.forget_backup(&path);
                if !same_file(&from, &path) {
                    let _ = self.scratch.forget_backup(&from);
                    if self.scratch.owns(&from) {
                        let _ = self.scratch.remove(&from);
                    }
                }
                return Ok(FileEvent::Saved { path, stamp });
            }
            Err(SaveError::ChangedOutside) => SaveProblem::ChangedOutside,
            Err(SaveError::FolderNotWritable) => SaveProblem::FolderNotWritable,
            Err(SaveError::FileNotWritable) => SaveProblem::FileNotWritable,
            Err(error @ SaveError::Io(_)) => return Err(damaged(error)),
        };
        Ok(FileEvent::NotSaved { path, problem })
    }
}

impl Core {
    /// Does one command around files.
    pub fn perform_file(&self, job: JobId, command: FileCommand) -> Result<(), ServiceError> {
        let Some(files) = &self.files else {
            return Err(damaged("This front end keeps no files."));
        };
        let opened = |path: &Path| files.open(path, None).map(FileEvent::Opened).map_err(damaged);
        let event = match command {
            FileCommand::Restore => FileEvent::Restored(Box::new(files.restore()?)),
            FileCommand::NewScratch => opened(&files.scratch.create().map_err(io)?)?,
            FileCommand::Open { path, tabs } => {
                if let Some(tab) = tabs.into_iter().find(|tab| same_file(tab, &path)) {
                    self.jobs.emit(job, EventKind::File(FileEvent::AlreadyOpen(tab)));
                    return Ok(());
                }
                let backups = files.scratch.backups().map_err(io)?;
                let backup = backups.iter().find(|b| b.file == path);
                FileEvent::Opened(files.open(&path, backup).map_err(damaged)?)
            }
            FileCommand::Keep(keep) => return files.keep(keep).map_err(io),
            FileCommand::Save(request) => files.save(request)?,
            FileCommand::Close(path) => {
                if files.scratch.owns(&path) {
                    files.scratch.close(&path).map_err(io)?;
                } else {
                    files.scratch.forget_backup(&path).map_err(io)?;
                }
                return Ok(());
            }
            FileCommand::ListClosed => {
                FileEvent::Closed(files.scratch.closed(SystemTime::now()).map_err(io)?)
            }
            FileCommand::Reopen(path) => opened(&files.scratch.reopen(&path).map_err(io)?)?,
            FileCommand::Check(path) => {
                let stamp = Stamp::read(&path).map_err(io)?;
                FileEvent::Checked { path, stamp }
            }
            FileCommand::SaveSession(state) => return files.session.save(&state).map_err(damaged),
            FileCommand::SaveSettings { old, new } => {
                return files.settings.change(&old, &new).map_err(damaged);
            }
            FileCommand::ReadSettings => FileEvent::Settings(Box::new(files.read_settings())),
        };
        self.jobs.emit(job, EventKind::File(event));
        Ok(())
    }
}
