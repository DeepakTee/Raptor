//! Tabs, files and settings through the service, as the window uses them.

use std::{
    fs,
    path::{Path, PathBuf},
};

use raptor_app::*;

struct Window {
    service: LocalService,
    events: EventStream,
}

impl Window {
    fn open(root: &Path) -> Self {
        let folders = Some(Folders::inside(root).unwrap());
        let service = LocalService::new(Setup { folders, ..Setup::default() });
        let events = service.events();
        Self { service, events }
    }

    fn ask(&self, command: FileCommand) -> Result<Option<FileEvent>, ServiceError> {
        let command = Command::File(command);
        let request = Request { actor: Actor::User, command, limits: Limits::default() };
        let job = self.service.submit(request);
        let mut answer = None;
        loop {
            let event = self.events.next_blocking().unwrap();
            assert_eq!(event.job, job);
            match event.kind {
                EventKind::File(event) => answer = Some(event),
                EventKind::Finished { .. } => return Ok(answer),
                EventKind::Failed(error) => return Err(error),
                other => panic!("{other:?}"),
            }
        }
    }

    fn opened(&self, command: FileCommand) -> OpenFile {
        match self.ask(command) {
            Ok(Some(FileEvent::Opened(file))) => file,
            _ => panic!("no file was opened"),
        }
    }

    fn keep(&self, file: &OpenFile, text: &str) {
        self.ask(FileCommand::Keep(KeepText {
            path: file.path.clone(),
            text: text.into(),
            format: file.format,
            based_on: file.stamp,
        }))
        .unwrap();
    }

    fn save(&self, file: &OpenFile, path: &Path, text: &str, replaces: Replaces) -> FileEvent {
        let request = SaveText {
            from: file.path.clone(),
            path: path.into(),
            text: text.into(),
            format: file.format,
            replaces,
            how: How::Safely,
            others: Vec::new(),
        };
        self.ask(FileCommand::Save(request)).unwrap().unwrap()
    }

    fn restore(&self) -> Restored {
        match self.ask(FileCommand::Restore) {
            Ok(Some(FileEvent::Restored(restored))) => *restored,
            _ => panic!("nothing was restored"),
        }
    }
}

fn open(path: &Path) -> FileCommand {
    FileCommand::Open { path: path.into(), tabs: vec![] }
}

fn tab(file: &OpenFile) -> TabState {
    TabState { file: file.path.clone(), cursor: 3, ..TabState::default() }
}

#[test]
fn everything_comes_back_after_a_crash() {
    let root = tempfile::tempdir().unwrap();
    let (mine, gone) = (root.path().join("mine.sql"), root.path().join("gone.sql"));
    fs::write(&mine, "SELECT 1\r\n").unwrap();
    fs::write(&gone, "x").unwrap();

    let window = Window::open(root.path());
    let one = window.opened(FileCommand::NewScratch);
    let two = window.opened(FileCommand::NewScratch);
    let (file, gone_file) = (window.opened(open(&mine)), window.opened(open(&gone)));
    assert!(one.scratch && !file.scratch && !file.unsaved);
    let session = SessionState {
        tabs: vec![tab(&file), tab(&gone_file), tab(&one)],
        active: 2,
        ..SessionState::default()
    };
    window.ask(FileCommand::SaveSession(Box::new(session))).unwrap();
    window.keep(&one, "SELECT 'one'");
    window.keep(&two, "SELECT 'two'");
    window.keep(&file, "SELECT 1\nmore\n");
    assert_eq!(fs::read(&mine).unwrap(), b"SELECT 1\r\n", "only a save writes the file");
    fs::remove_file(&gone).unwrap();
    drop(window);

    let window = Window::open(root.path());
    let restored = window.restore();
    let texts: Vec<_> = restored.files.iter().map(|f| (&*f.text, f.unsaved)).collect();
    // The second scratch file was not in the session, but its text counts.
    let expected = [("SELECT 1\nmore\n", true), ("SELECT 'one'", false), ("SELECT 'two'", false)];
    assert_eq!(texts, expected);
    assert_eq!(restored.session.tabs.len(), 3);
    assert_eq!(restored.session.active, 1, "the same tab is in front");
    assert_eq!(restored.session.tabs[1].cursor, 3);
    assert_eq!(restored.missing, [gone]);

    // Saving writes the file as it was, and forgets the backup.
    let file = &restored.files[0];
    let saved = window.save(file, &mine, &file.text, Replaces::Only(file.stamp));
    assert!(matches!(saved, FileEvent::Saved { .. }));
    assert_eq!(fs::read(&mine).unwrap(), b"SELECT 1\r\nmore\r\n");
    assert!(!window.restore().files[0].unsaved);
}

#[test]
fn saving_a_scratch_file_moves_it() {
    let root = tempfile::tempdir().unwrap();
    let window = Window::open(root.path());
    let scratch = window.opened(FileCommand::NewScratch);
    window.keep(&scratch, "SELECT 1");
    let path = root.path().join("top.sql");

    let missing = root.path().join("no/such/folder.sql");
    let request = SaveText {
        from: scratch.path.clone(),
        path: missing,
        text: "SELECT 1".into(),
        format: scratch.format,
        replaces: Replaces::Anything,
        how: How::Safely,
        others: Vec::new(),
    };
    assert!(window.ask(FileCommand::Save(request)).is_err());
    assert!(scratch.path.exists(), "it stays until the new file is safe");

    let saved = window.save(&scratch, &path, "SELECT 1", Replaces::Anything);
    let FileEvent::Saved { stamp, .. } = saved else { panic!() };
    assert_eq!(fs::read(&path).unwrap(), b"SELECT 1");
    assert!(!scratch.path.exists());

    fs::write(&path, "theirs").unwrap();
    let file = OpenFile { path: path.clone(), stamp, scratch: false, ..scratch };
    let checked = window.ask(FileCommand::Check(path.clone())).unwrap();
    let theirs = Some(Stamp::of(b"theirs"));
    assert!(checked == Some(FileEvent::Checked { path: path.clone(), stamp: theirs }));
    let refused = window.save(&file, &path, "mine", Replaces::Only(stamp));
    let problem = SaveProblem::ChangedOutside;
    assert!(refused == FileEvent::NotSaved { path: path.clone(), problem });
    assert_eq!(fs::read(&path).unwrap(), b"theirs");
}

#[test]
fn closed_tabs_open_again() {
    let root = tempfile::tempdir().unwrap();
    let window = Window::open(root.path());
    let scratch = window.opened(FileCommand::NewScratch);
    window.keep(&scratch, "SELECT 1");
    window.ask(FileCommand::Close(scratch.path.clone())).unwrap();
    let Ok(Some(FileEvent::Closed(closed))) = window.ask(FileCommand::ListClosed) else { panic!() };
    assert_eq!(closed[0].name, "query-1.sql");
    let again = window.opened(FileCommand::Reopen(closed[0].path.clone()));
    assert!(again.scratch && again.text == "SELECT 1");

    // One file never gets two tabs, whatever name it is opened by.
    let (mine, link) = (root.path().join("mine.sql"), root.path().join("link.sql"));
    fs::write(&mine, "x").unwrap();
    std::os::unix::fs::symlink(&mine, &link).unwrap();
    let command = FileCommand::Open { path: link, tabs: vec![mine.clone()] };
    assert!(window.ask(command).unwrap() == Some(FileEvent::AlreadyOpen(mine)));
}

#[test]
fn settings_that_make_no_sense_are_reported_and_kept() {
    let root = tempfile::tempdir().unwrap();
    let window = Window::open(root.path());
    let settings = Settings { theme: "dark".into(), ..Settings::default() };
    let save =
        || FileCommand::SaveSettings { old: Box::default(), new: Box::new(settings.clone()) };
    window.ask(save()).unwrap();
    assert_eq!(window.restore().settings.settings, settings);
    let path = root.path().join("config/settings.toml");
    fs::write(&path, "theme = ").unwrap();
    let read = window.restore().settings;
    assert_eq!(read.settings, Settings::default());
    assert!(read.problem.unwrap().contains("settings.toml"));
    assert!(window.ask(save()).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"theme = ");
}

#[test]
fn only_the_window_may_touch_tabs() {
    let service = LocalService::new(Setup::default());
    let events = service.events();
    let command = Command::File(FileCommand::Close(PathBuf::from("/x")));
    service.submit(Request { actor: Actor::Cli, command, limits: Limits::default() });
    let refused = ServiceError::Refused(Refusal::NotAllowed);
    assert_eq!(events.next_blocking().unwrap().kind, EventKind::Failed(refused));
}
