//! Real processes that are killed, and a real disk that is full.

use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use raptor_store::{Autosave, Folders, How, Replaces, SaveError, ScratchStore, TextFormat, save};

const FOLDER: &str = "RAPTOR_TEST_FOLDER";

/// Starts one of the helpers below in a process of its own.
fn helper(name: &str, folder: &Path) -> std::process::Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--ignored", "--nocapture"])
        .env(FOLDER, folder)
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

fn now() -> u128 {
    std::time::UNIX_EPOCH.elapsed().unwrap().as_millis()
}

/// Each line holds the time at which it was typed.
#[test]
#[ignore = "runs in a process of its own"]
fn helper_types_without_a_pause() {
    let folder = std::env::var_os(FOLDER).expect("started by another test");
    let store = ScratchStore::new(&Folders::inside(Path::new(&folder)).unwrap()).unwrap();
    let path = store.create().unwrap();
    let (mut text, mut autosave) = (String::new(), Autosave::default());
    loop {
        text.push_str(&format!("{}\n", now()));
        autosave.changed(Instant::now());
        if autosave.take(Instant::now()) {
            store.write(&path, &text).unwrap();
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_crash_while_typing_loses_at_most_a_second() {
    // At the same time, each killed at another point between two writes.
    let runs: Vec<_> = (0..12_u64)
        .map(|run| {
            thread::spawn(move || {
                let folder = tempfile::tempdir().unwrap();
                let mut child = helper("helper_types_without_a_pause", folder.path());
                thread::sleep(Duration::from_millis(2500 + run * 83));
                let killed = now();
                child.kill().unwrap();
                child.wait().unwrap();
                let folders = Folders::inside(folder.path()).unwrap();
                let files = ScratchStore::new(&folders).unwrap().list().unwrap();
                let text = fs::read_to_string(&files[0]).unwrap();
                assert!(text.ends_with('\n'), "the file is whole");
                let last: u128 = text.lines().last().unwrap().parse().unwrap();
                killed.saturating_sub(last)
            })
        })
        .collect();
    let lost: Vec<_> = runs.into_iter().map(|run| run.join().unwrap()).collect();
    println!("lost at each kill, in ms: {lost:?}");
    assert!(lost.iter().all(|&lost| lost <= 1000), "{lost:?}");
}

#[test]
#[ignore = "runs in a process of its own"]
fn helper_saves_again_and_again() {
    let folder = std::env::var_os(FOLDER).expect("started by another test");
    let path = Path::new(&folder).join("a.sql");
    for number in 0..=u64::MAX {
        let text = format!("{number}\n").repeat(200_000);
        save(&path, &text, TextFormat::default(), Replaces::Anything, How::Safely).unwrap();
    }
}

#[test]
fn a_crash_while_saving_leaves_a_whole_file() {
    let runs: Vec<_> = (0..12_u64)
        .map(|run| {
            thread::spawn(move || {
                let folder = tempfile::tempdir().unwrap();
                let path = folder.path().join("a.sql");
                fs::write(&path, "first\n").unwrap();
                let mut child = helper("helper_saves_again_and_again", folder.path());
                thread::sleep(Duration::from_millis(500 + run * 37));
                child.kill().unwrap();
                child.wait().unwrap();
                let text = fs::read_to_string(&path).unwrap();
                let first = text.lines().next().unwrap();
                assert!(text.lines().all(|line| line == first), "two versions are mixed");
                if first == "first" {
                    return 0;
                }
                assert_eq!(text.lines().count(), 200_000);
                first.parse::<u32>().unwrap() + 1
            })
        })
        .collect();
    let saves: Vec<_> = runs.into_iter().map(|run| run.join().unwrap()).collect();
    println!("saves before each kill: {saves:?}");
    assert!(saves.iter().any(|&n| n > 0), "no kill came while saving");
}

/// A small disk in a file. Needs no special rights.
struct Disk {
    folder: tempfile::TempDir,
}

impl Disk {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let image = folder.path().join("disk.dmg").into_os_string().into_string().unwrap();
        let place = folder.path().join("disk").into_os_string().into_string().unwrap();
        let run = |arguments: &[&str]| {
            let output = Command::new("/usr/bin/hdiutil").args(arguments).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        };
        run(&["create", "-size", "4m", "-fs", "HFS+", "-volname", "raptor-test", &image]);
        run(&["attach", "-nobrowse", "-mountpoint", &place, &image]);
        Self { folder }
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let place = self.folder.path().join("disk");
        let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-force"]).arg(place).output();
    }
}

#[test]
fn a_full_disk_keeps_the_old_file() {
    let disk = Disk::new();
    let folder = disk.folder.path().join("disk");
    let path = folder.join("a.sql");
    let write =
        |text: &str| save(&path, text, TextFormat::default(), Replaces::Anything, How::Safely);
    write("old").unwrap();
    let result = write(&"x".repeat(8 * 1024 * 1024));
    let Err(SaveError::Io(error)) = result else { panic!("{result:?}") };
    assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
    assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    for entry in fs::read_dir(&folder).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(!name.ends_with(".tmp"), "{name} was left over");
    }
    write("new").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "new");
}
