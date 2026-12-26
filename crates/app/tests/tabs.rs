//! Every rule about tabs, through the service and without a window.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    env, fs,
    io::{BufRead as _, BufReader, Write as _},
    path::{Path, PathBuf},
    process::{Command as Program, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use raptor_app::*;
use tempfile::TempDir;

/// Does what the window does: holds the texts and performs the steps.
struct Desk {
    service: LocalService,
    events: EventStream,
    tabs: Tabs,
    session: SessionState,
    texts: Rc<RefCell<HashMap<TabId, String>>>,
    /// What the save panel will answer.
    chosen: Option<PathBuf>,
    /// What the save panel suggested.
    suggested: Option<(Option<PathBuf>, String)>,
    told: Vec<String>,
    now: Instant,
}

impl Desk {
    fn open(root: &Path) -> Self {
        let folders = Some(Folders::inside(root).unwrap());
        let service = LocalService::new(Setup { folders, ..Setup::default() });
        let events = service.events();
        let mut desk = Self {
            service,
            events,
            tabs: Tabs::default(),
            session: SessionState::default(),
            texts: Rc::default(),
            chosen: None,
            suggested: None,
            told: Vec::new(),
            now: Instant::now(),
        };
        let restored = desk.ask(FileCommand::Restore).into_iter().find_map(|event| match event {
            EventKind::File(FileEvent::Restored(restored)) => Some(*restored),
            _ => None,
        });
        let restored = restored.unwrap();
        let (tabs, steps) = Tabs::restore(&restored, desk.now);
        (desk.tabs, desk.session) = (tabs, restored.session);
        desk.perform(steps);
        desk
    }

    fn ask(&self, command: FileCommand) -> Vec<EventKind> {
        let command = Command::File(command);
        let request = Request { actor: Actor::User, command, limits: Limits::default() };
        self.service.submit(request);
        let mut heard = Vec::new();
        loop {
            let event = self.events.next_blocking().unwrap().kind;
            let last = matches!(event, EventKind::Finished { .. } | EventKind::Failed(_));
            heard.push(event);
            if last {
                return heard;
            }
        }
    }

    fn does(&mut self, change: impl FnOnce(&mut Tabs, Instant, Texts<'_>) -> Vec<Step>) {
        let texts = self.texts.clone();
        let read = move |id| texts.borrow().get(&id).cloned().unwrap_or_default();
        let steps = change(&mut self.tabs, self.now, &read);
        self.perform(steps);
    }

    fn perform(&mut self, steps: Vec<Step>) {
        let mut steps = VecDeque::from(steps);
        while let Some(step) = steps.pop_front() {
            match step {
                Step::Send(command, why) => {
                    for event in self.ask(*command) {
                        self.does(|tabs, now, texts| tabs.heard(&why, event, now, texts));
                    }
                }
                Step::Load(id, text) => {
                    self.texts.borrow_mut().insert(id, text);
                }
                Step::Drop(id) => {
                    self.texts.borrow_mut().remove(&id).unwrap();
                }
                Step::AskWhere { tab, folder, name } => {
                    self.suggested = Some((folder, name));
                    let chosen = self.chosen.take();
                    self.does(|tabs, _, texts| tabs.save_as(tab, chosen, texts));
                }
                Step::Tell(text) => self.told.push(text),
            }
        }
    }

    fn front(&self) -> TabId {
        self.tabs.active().unwrap().id
    }

    fn tab(&self) -> &Tab {
        self.tabs.active().unwrap()
    }

    fn text(&self) -> String {
        self.texts.borrow()[&self.front()].clone()
    }

    fn write(&mut self, text: &str) {
        let id = self.front();
        self.texts.borrow_mut().insert(id, text.into());
        self.tabs.changed(id, self.now);
    }

    /// Lets time pass.
    fn rest(&mut self) {
        self.now += Duration::from_secs(1);
        self.does(|tabs, now, texts| tabs.keep(now, texts));
    }

    fn new_tab(&mut self) {
        self.does(|tabs, _, _| tabs.new_tab());
    }

    fn open_file(&mut self, path: &Path) {
        self.does(|tabs, _, _| tabs.open(&[path.into()]));
    }

    fn save(&mut self) {
        let id = self.front();
        self.does(|tabs, _, texts| tabs.save(id, texts));
    }

    fn close(&mut self) {
        let id = self.front();
        self.does(|tabs, _, texts| tabs.close(id, texts));
    }

    /// Answers the question, which must be this one.
    fn answer(&mut self, ask: Ask, choice: Choice) {
        assert_eq!(self.tabs.question().map(|(_, ask)| ask), Some(ask));
        assert!(ask.choices().contains(&choice));
        self.does(|tabs, now, texts| tabs.answer(choice, now, texts));
    }

    fn check(&mut self) {
        self.does(|tabs, _, _| tabs.check_all());
    }

    fn names(&self) -> Vec<String> {
        self.tabs.all().iter().map(|tab| self.tabs.title(tab.id)).collect()
    }

    fn save_session(&mut self) {
        self.tabs.store(&mut self.session);
        self.ask(FileCommand::SaveSession(Box::new(self.session.clone())));
    }
}

/// The app's folder and a folder of the user.
fn folders() -> (TempDir, TempDir) {
    (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
}

fn file(folder: &TempDir, name: &str, text: &str) -> PathBuf {
    let path = folder.path().join(name);
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn a_scratch_tab_is_written_by_itself_and_can_be_opened_again() {
    let (root, _) = folders();
    let mut desk = Desk::open(root.path());
    assert_eq!(desk.names(), ["query-1.sql"]);
    desk.write("SELECT 1");
    assert!(!desk.tab().unsaved, "scratch tabs have no mark");
    assert_eq!(fs::read_to_string(&desk.tab().path).unwrap(), "");
    desk.rest();
    assert_eq!(fs::read_to_string(&desk.tab().path).unwrap(), "SELECT 1");

    // What was typed last is closed with it.
    desk.write("SELECT 2");
    desk.close();
    assert!(desk.tabs.question().is_none());
    assert_eq!(desk.text(), "", "there is always a tab");
    desk.does(|tabs, _, _| tabs.reopen());
    assert_eq!(desk.text(), "SELECT 2");
}

#[test]
fn closed_tabs_come_back_latest_first_also_after_a_restart() {
    let (root, user) = folders();
    let saved = file(&user, "a.sql", "SELECT 'a'");
    let mut desk = Desk::open(root.path());
    desk.write("SELECT 'first'");
    desk.close();
    desk.open_file(&saved);
    let id = desk.front();
    desk.tabs.put_cursor(id, 3, 0);
    desk.close();
    desk.does(|tabs, _, _| tabs.reopen());
    assert_eq!((desk.tab().path.clone(), desk.tab().cursor), (saved, 3));
    desk.does(|tabs, _, _| tabs.reopen());
    assert_eq!(desk.text(), "SELECT 'first'");
    desk.close();
    drop(desk);

    let mut desk = Desk::open(root.path());
    desk.does(|tabs, _, _| tabs.reopen());
    assert_eq!(desk.text(), "SELECT 'first'");
    desk.does(|tabs, _, _| tabs.reopen());
    assert_eq!(desk.told, ["No tab was closed."]);
}

#[test]
fn a_saved_tab_is_written_only_on_save() {
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one\r\n");
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    assert_eq!(desk.text(), "one\n");
    desk.write("two\n");
    assert!(desk.tab().unsaved);
    desk.rest();
    assert_eq!(fs::read_to_string(&path).unwrap(), "one\r\n");
    desk.save();
    assert_eq!(fs::read_to_string(&path).unwrap(), "two\r\n", "the line ends stay");
    assert!(!desk.tab().unsaved);
}

#[test]
fn saving_a_scratch_tab_asks_where() {
    let (root, user) = folders();
    let mut desk = Desk::open(root.path());
    desk.write("SELECT 1");
    desk.rest();
    let scratch = desk.tab().path.clone();
    desk.save();
    assert_eq!(desk.suggested, Some((None, "query-1.sql".into())));
    assert!(desk.tab().scratch, "nothing was chosen");
    let path = user.path().join("mine.sql");
    desk.chosen = Some(path.clone());
    desk.save();
    assert_eq!(fs::read_to_string(&path).unwrap(), "SELECT 1");
    assert_eq!(desk.names(), ["mine.sql"]);
    assert!(!desk.tab().scratch && !scratch.exists());

    // Save As of a saved tab leaves the old file.
    let other = user.path().join("other.sql");
    let id = desk.front();
    desk.chosen = Some(other.clone());
    desk.does(|tabs, _, _| tabs.ask_where(id));
    assert_eq!(desk.suggested.as_ref().unwrap().0.as_deref(), Some(user.path()));
    assert!(path.exists() && other.exists());
    assert_eq!(desk.tab().path, other);
}

#[test]
fn a_file_of_another_tab_is_not_replaced() {
    let (root, user) = folders();
    let path = file(&user, "a.sql", "mine");
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    desk.new_tab();
    desk.write("other");
    desk.chosen = Some(path.clone());
    desk.save();
    assert_eq!(desk.told, ["This file is open in another tab. Close that tab first."]);
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
}

#[test]
fn closing_with_changes_asks() {
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one");
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    desk.write("two");
    desk.close();
    desk.answer(Ask::Unsaved, Choice::Cancel);
    assert_eq!(desk.text(), "two");
    desk.close();
    desk.answer(Ask::Unsaved, Choice::Save);
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    assert_eq!(desk.names(), ["query-1.sql"]);

    desk.open_file(&path);
    desk.write("three");
    desk.rest();
    desk.close();
    desk.answer(Ask::Unsaved, Choice::Discard);
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    desk.open_file(&path);
    assert_eq!(desk.text(), "two", "the backup is gone, too");
}

#[test]
fn an_open_transaction_is_asked_about_first() {
    let (root, _) = folders();
    let mut desk = Desk::open(root.path());
    desk.write("BEGIN");
    let id = desk.front();
    desk.tabs.set_transaction(id, true);
    desk.close();
    desk.answer(Ask::Transaction, Choice::Cancel);
    assert_eq!(desk.front(), id);
    desk.close();
    desk.answer(Ask::Transaction, Choice::CloseAnyway);
    assert_ne!(desk.front(), id);
}

#[test]
fn close_others_asks_one_after_the_other() {
    let (root, user) = folders();
    let mut desk = Desk::open(root.path());
    for name in ["a.sql", "b.sql", "c.sql"] {
        desk.open_file(&file(&user, name, "old"));
        desk.write("new");
    }
    desk.new_tab();
    let last = desk.front();
    desk.does(|tabs, _, texts| tabs.close_others(last, texts));
    desk.answer(Ask::Unsaved, Choice::Save);
    desk.answer(Ask::Unsaved, Choice::Cancel);
    assert_eq!(desk.tabs.question(), None);
    assert_eq!(desk.names(), ["b.sql", "c.sql", "query-2.sql"]);
    desk.does(|tabs, _, texts| tabs.close_others(last, texts));
    desk.answer(Ask::Unsaved, Choice::Discard);
    desk.answer(Ask::Unsaved, Choice::Discard);
    assert_eq!(desk.tabs.all().len(), 1);
    assert_eq!(desk.front(), last);
}

#[test]
fn changes_by_other_programs_are_noticed() {
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one");
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    fs::write(&path, "theirs").unwrap();
    desk.check();
    assert_eq!(desk.text(), "theirs", "a clean tab follows silently");
    assert!(!desk.tab().unsaved && desk.told.is_empty());

    desk.write("mine");
    desk.rest();
    fs::write(&path, "theirs again").unwrap();
    desk.check();
    desk.answer(Ask::Changed, Choice::KeepMine);
    desk.check();
    assert_eq!(desk.tabs.question(), None, "it asks once");
    desk.save();
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");

    desk.write("mine again");
    desk.rest();
    fs::write(&path, "theirs at last").unwrap();
    desk.check();
    desk.answer(Ask::Changed, Choice::LoadFromDisk);
    assert_eq!(desk.text(), "theirs at last");
    assert!(!desk.tab().unsaved);
    drop(desk);
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    assert_eq!(desk.text(), "theirs at last", "no backup is left");
}

#[test]
fn saving_never_replaces_unseen_changes() {
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one");
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    desk.write("mine");
    fs::write(&path, "theirs").unwrap();
    desk.save();
    desk.answer(Ask::WouldReplace, Choice::Cancel);
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
    assert!(desk.tab().unsaved);
    desk.save();
    let copy = user.path().join("copy.sql");
    desk.chosen = Some(copy.clone());
    desk.answer(Ask::WouldReplace, Choice::SaveAs);
    assert_eq!(fs::read_to_string(&copy).unwrap(), "mine");
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");

    fs::write(&copy, "theirs").unwrap();
    desk.write("mine 2");
    desk.save();
    desk.answer(Ask::WouldReplace, Choice::Replace);
    assert_eq!(fs::read_to_string(&copy).unwrap(), "mine 2");
}

#[test]
fn a_deleted_file_keeps_its_text() {
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one");
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    fs::remove_file(&path).unwrap();
    desk.check();
    desk.check();
    assert_eq!(desk.told, ["a.sql was deleted. Save it to keep it."]);
    assert!(desk.tab().unsaved);
    desk.rest();
    drop(desk);
    let mut desk = Desk::open(root.path());
    let place = desk.tabs.all().iter().find(|tab| !tab.scratch).unwrap().id;
    desk.does(|tabs, _, _| tabs.select(place));
    assert_eq!(desk.text(), "one");
    desk.save();
    desk.answer(Ask::WouldReplace, Choice::Replace);
    assert_eq!(fs::read_to_string(&path).unwrap(), "one");
}

#[test]
fn folders_and_files_that_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one");
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    desk.write("two");
    mode(user.path(), 0o500);
    desk.save();
    desk.answer(Ask::FolderNotWritable, Choice::Cancel);
    assert_eq!(fs::read_to_string(&path).unwrap(), "one");
    desk.save();
    desk.answer(Ask::FolderNotWritable, Choice::SaveInPlace);
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    mode(user.path(), 0o700);

    // The question is about the file that was chosen, not the one that is open.
    let locked = tempfile::tempdir().unwrap();
    let chosen = file(&locked, "b.sql", "old");
    mode(locked.path(), 0o500);
    let id = desk.front();
    desk.write("three");
    desk.chosen = Some(chosen.clone());
    desk.does(|tabs, _, _| tabs.ask_where(id));
    desk.answer(Ask::FolderNotWritable, Choice::SaveInPlace);
    mode(locked.path(), 0o700);
    assert_eq!(fs::read_to_string(&chosen).unwrap(), "three");
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    assert_eq!(desk.tab().path, chosen);

    mode(&chosen, 0o400);
    desk.write("four");
    desk.save();
    desk.answer(Ask::FileNotWritable, Choice::Cancel);
    assert_eq!(fs::read_to_string(&chosen).unwrap(), "three");
}

#[test]
fn a_file_that_is_not_utf_8_can_only_be_looked_at() {
    let (root, user) = folders();
    let path = user.path().join("old.sql");
    fs::write(&path, b"caf\xe9").unwrap();
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    assert!(desk.tab().read_only);
    desk.answer(Ask::NotUtf8, Choice::LookOnly);
    let copy = user.path().join("new.sql");
    desk.chosen = Some(copy.clone());
    desk.save();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "café");
    assert_eq!(fs::read(&path).unwrap(), b"caf\xe9");
    assert!(!desk.tab().read_only);
}

#[test]
fn the_same_file_is_open_once() {
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one");
    let link = user.path().join("link.sql");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    let id = desk.front();
    desk.new_tab();
    desk.open_file(&link);
    assert_eq!(desk.front(), id);
    // Asked for twice before the first is there.
    let other = file(&user, "b.sql", "two");
    desk.does(|tabs, _, _| tabs.open(&[other.clone(), other]));
    assert_eq!(desk.names(), ["query-1.sql", "a.sql", "query-2.sql", "b.sql"]);
}

#[test]
fn files_with_the_same_name_show_their_folder() {
    let (root, user) = folders();
    let mut desk = Desk::open(root.path());
    for folder in ["x", "y"] {
        fs::create_dir(user.path().join(folder)).unwrap();
        desk.open_file(&file(&user, &format!("{folder}/a.sql"), ""));
    }
    assert_eq!(desk.names(), ["query-1.sql", "a.sql (x)", "a.sql (y)"]);
}

#[test]
fn tabs_move_and_are_switched() {
    let (root, _) = folders();
    let mut desk = Desk::open(root.path());
    desk.new_tab();
    desk.new_tab();
    let ids: Vec<_> = desk.tabs.all().iter().map(|tab| tab.id).collect();
    assert_eq!(desk.front(), ids[2]);
    desk.does(|tabs, _, _| tabs.step(true));
    assert_eq!(desk.front(), ids[0], "it goes round");
    desk.does(|tabs, _, _| tabs.step(false));
    assert_eq!(desk.front(), ids[2]);
    desk.tabs.move_to(ids[2], ids[0]);
    assert_eq!(desk.names(), ["query-3.sql", "query-1.sql", "query-2.sql"]);
    assert_eq!(desk.front(), ids[2], "the same tab stays in front");
    desk.close();
    assert_eq!(desk.front(), ids[0], "then its neighbor");
}

#[test]
fn everything_comes_back_after_a_restart() {
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one");
    let gone = file(&user, "gone.sql", "");
    let mut desk = Desk::open(root.path());
    desk.write("SELECT 1");
    desk.open_file(&gone);
    desk.open_file(&path);
    desk.write("changed");
    let id = desk.front();
    desk.tabs.connect(id, Some(ProfileId("p".into())), Some("shop".into()));
    desk.tabs.put_cursor(id, 4, 0);
    desk.save_session();
    desk.does(|tabs, _, texts| tabs.keep_all(texts));
    drop(desk);
    fs::remove_file(&gone).unwrap();

    let mut desk = Desk::open(root.path());
    assert_eq!(desk.names(), ["query-1.sql", "a.sql"]);
    assert_eq!(desk.told, ["These files are gone: gone.sql."]);
    let tab = desk.tab();
    assert!(tab.unsaved);
    assert_eq!((tab.cursor, tab.schema.as_deref()), (4, Some("shop")));
    assert_eq!(desk.text(), "changed");
    assert_eq!(fs::read_to_string(&path).unwrap(), "one", "the user's file has nothing new");
    desk.new_tab();
    assert_eq!(desk.tab().profile, Some(ProfileId("p".into())), "a new tab stays connected");

    // Without the session file the texts are still there.
    drop(desk);
    for name in ["session.json", "session.previous.json"] {
        let _ = fs::remove_file(root.path().join("data").join(name));
    }
    let desk = Desk::open(root.path());
    let texts = desk.texts.borrow();
    assert!(texts.values().any(|text| text == "SELECT 1"));
    assert!(texts.values().any(|text| text == "changed"));
}

#[test]
fn what_is_typed_while_saving_is_not_lost() {
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one");
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    desk.write("two");
    desk.rest();
    let id = desk.front();
    let steps = desk.tabs.save(id, &|_| "two".into());
    desk.write("two and more");
    desk.perform(steps);
    assert!(desk.tab().unsaved);
    desk.rest();
    drop(desk);
    let desk = Desk::open(root.path());
    assert!(desk.texts.borrow().values().any(|text| text == "two and more"));
}

#[test]
fn text_that_cannot_be_kept_is_not_closed_silently() {
    use std::os::unix::fs::PermissionsExt as _;
    let (root, _) = folders();
    let mut desk = Desk::open(root.path());
    let folder = desk.tab().path.parent().unwrap().to_path_buf();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
    desk.write("SELECT 1");
    desk.rest();
    desk.rest();
    assert_eq!(desk.told.len(), 1, "said once: {:?}", desk.told);
    desk.close();
    desk.answer(Ask::Unsaved, Choice::Cancel);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    desk.rest();
    assert_eq!(fs::read_to_string(&desk.tab().path).unwrap(), "SELECT 1");
    desk.close();
    assert_eq!(desk.tabs.question(), None);
}

const CHILD: &str = "RAPTOR_TABS_CHILD";

/// Types without a pause until it is killed. Not a test of its own.
#[test]
fn typist() {
    let Some(root) = env::var_os(CHILD) else { return };
    let mut desk = Desk::open(Path::new(&root));
    let mut out = std::io::stdout();
    for count in 0..=u64::MAX {
        desk.now = Instant::now();
        desk.write(&format!("{count}"));
        writeln!(out, "typed {count}").unwrap();
        out.flush().unwrap();
        desk.does(|tabs, now, texts| tabs.keep(now, texts));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_force_quit_while_typing_loses_at_most_a_second() {
    for after in [1300, 1750, 2200] {
        let (root, _) = folders();
        let mut child = Program::new(env::current_exe().unwrap())
            .args(["--exact", "typist", "--nocapture"])
            .env(CHILD, root.path())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut typed = Vec::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(after) {
            let line = lines.next().unwrap().unwrap();
            if let Some((_, count)) = line.split_once("typed ") {
                typed.push((Instant::now(), count.parse::<u64>().unwrap()));
            }
        }
        child.kill().unwrap();
        child.wait().unwrap();
        let end = Instant::now();
        let desk = Desk::open(root.path());
        let kept: u64 = desk.text().parse().unwrap_or_default();
        // The first letter that is lost.
        let lost = typed.iter().find(|(_, count)| *count > kept).map_or(end, |(at, _)| *at);
        let lost = end - lost;
        println!("lost {} ms", lost.as_millis());
        assert!(lost <= Duration::from_secs(1), "{lost:?}");
    }
}

#[test]
fn replacing_a_changed_file_in_a_protected_folder_asks_each_question_once() {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let (root, user) = folders();
    let path = file(&user, "a.sql", "one");
    let mut desk = Desk::open(root.path());
    desk.open_file(&path);
    desk.write("mine");
    fs::write(&path, "theirs").unwrap();
    mode(user.path(), 0o500);
    desk.save();
    desk.answer(Ask::WouldReplace, Choice::Replace);
    desk.answer(Ask::FolderNotWritable, Choice::SaveInPlace);
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
    assert!(!desk.tab().unsaved);
    // The next save has to ask again.
    desk.write("mine 2");
    fs::write(&path, "theirs 2").unwrap();
    desk.save();
    desk.answer(Ask::WouldReplace, Choice::Cancel);
    mode(user.path(), 0o700);
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs 2");
}
