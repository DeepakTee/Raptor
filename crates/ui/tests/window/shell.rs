//! The palette, shortcuts, themes and layout.

use std::fs;

use raptor_app::{Command, EventKind, FileCommand};
use raptor_ui::{backend::Backend, theme::ActiveLook as _};

use crate::support::{App, start, wait};

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn theme(app: &mut App) -> String {
    app.cx.update(|_, cx| cx.look().theme.name.to_string())
}

#[test]
fn the_palette_finds_and_runs_actions() {
    let mut app = start(folder());
    app.keys("cmd-shift-p");
    let all = app.labels();
    assert!(all.contains(&"Show or Hide Schema".into()) && all.contains(&"Quit Raptor".into()));
    app.type_text("hide sch");
    assert_eq!(app.labels(), ["Show or Hide Schema"]);
    app.keys("enter");
    assert!(!app.is_picking());
    assert!(app.view.read_with(app.cx, |view, _| view.session().tree_hidden));
    // The focus is back, so shortcuts still work.
    app.keys("cmd-b");
    assert!(!app.view.read_with(app.cx, |view, _| view.session().tree_hidden));
}

#[test]
fn the_palette_works_with_arrows_and_escape() {
    let mut app = start(folder());
    app.keys("cmd-shift-p");
    let all = app.labels();
    let selected = |app: &mut App| {
        app.view.read_with(app.cx, |v, cx| v.picker().unwrap().read(cx).selected().unwrap())
    };
    app.keys("down down up");
    assert_eq!(selected(&mut app), all[1]);
    app.keys("up up");
    assert_eq!(&selected(&mut app), all.last().unwrap(), "it goes round");
    app.type_text("zzz");
    assert!(app.labels().is_empty());
    app.keys("enter");
    assert!(app.is_picking(), "there is nothing to choose");
    app.keys("escape");
    assert!(!app.is_picking());
}

#[test]
fn a_new_theme_file_needs_no_restart() {
    let mut app = start(folder());
    assert_eq!(theme(&mut app), "light");
    let themes = app.path().join("config/themes");
    fs::create_dir_all(&themes).unwrap();
    fs::write(themes.join("night.toml"), "appearance = \"dark\"\n").unwrap();
    app.keys("cmd-shift-p");
    app.type_text("choose theme");
    app.keys("enter");
    app.wait("the themes", |view, _| view.picker().is_some());
    let labels = app.labels();
    assert_eq!(labels[..3], ["Like the system", "light", "dark"]);
    assert_eq!(labels.last().unwrap(), "night");
    app.type_text("night");
    app.keys("enter");
    assert_eq!(theme(&mut app), "night");
    app.settle();
    let saved = fs::read_to_string(app.path().join("config/settings.toml")).unwrap();
    assert!(saved.contains("theme = \"night\""));
}

#[test]
fn a_well_known_theme_and_a_font_can_be_chosen() {
    let mut app = start(folder());
    let font = |app: &mut App| app.cx.update(|_, cx| cx.look().code_font.to_string());
    let mut choose = |action: &str, name: &str| {
        app.keys("cmd-shift-p");
        app.type_text(action);
        app.keys("enter");
        app.wait("the list", |view, _| view.picker().is_some());
        app.type_text(name);
        assert_eq!(app.labels()[0], name);
        app.keys("enter");
        app.settle();
        let saved = fs::read_to_string(app.path().join("config/settings.toml")).unwrap();
        (theme(&mut app), font(&mut app), saved)
    };
    let (theme, _, _) = choose("choose theme", "Solarized Dark");
    assert_eq!(theme, "Solarized Dark");
    let (theme, font, saved) = choose("choose font", "Menlo");
    assert_eq!((&*theme, &*font), ("Solarized Dark", "Menlo"));
    assert!(saved.contains("editor_font = \"Menlo\""), "{saved}");
    let (_, font, saved) = choose("choose font", "JetBrains Mono NL");
    assert_eq!(font, "JetBrains Mono NL");
    assert!(saved.contains("editor_font = \"\""), "{saved}");
}

#[test]
fn a_wrong_theme_falls_back_with_a_message() {
    let root = folder();
    let themes = root.path().join("config/themes");
    fs::create_dir_all(&themes).unwrap();
    fs::write(themes.join("night.toml"), "appearance = \"dark\"\n[colors]\ntext = 5\n").unwrap();
    fs::write(root.path().join("config/settings.toml"), "theme = \"night\"\n").unwrap();
    let mut app = start(root);
    assert_eq!(theme(&mut app), "light");
    let told = app.told().unwrap();
    assert!(told.contains("night") && told.contains("colors.text"), "{told}");
}

#[test]
fn text_size_and_layout_come_back() {
    let mut app = start(folder());
    app.keys("cmd-= cmd-= cmd--");
    app.keys("cmd-b");
    app.settle();
    let App { root, .. } = app;
    let restored = raptor_app::LocalService::new(raptor_app::Setup {
        folders: Some(raptor_app::Folders::inside(root.path()).unwrap()),
        ..Default::default()
    });
    let events = raptor_app::Service::events(&restored);
    raptor_app::Service::submit(
        &restored,
        raptor_app::Request {
            actor: raptor_app::Actor::User,
            command: Command::File(FileCommand::Restore),
            limits: Default::default(),
        },
    );
    let Some(EventKind::File(raptor_app::FileEvent::Restored(found))) =
        events.next_blocking().map(|event| event.kind)
    else {
        panic!()
    };
    assert_eq!(found.settings.settings.editor_size, 15.0);
    assert_eq!(found.settings.settings.interface_size, 14.0);
    assert!(found.session.tree_hidden && found.session.window.is_some());
}

#[test]
fn many_events_are_applied_together() {
    let app = start(folder());
    app.cx.run_until_parked();
    let before = app.cx.update(|_, cx| Backend::of(cx).read(cx).batches());
    let ended = std::rc::Rc::new(std::cell::Cell::new(0));
    app.cx.update(|_, cx| {
        for _ in 0..500 {
            let ended = ended.clone();
            Backend::send(cx, Command::ListProfiles, move |event, _| {
                if let EventKind::Finished { .. } = event {
                    ended.set(ended.get() + 1);
                }
            });
        }
    });
    // Time stands still for the window while the service works.
    std::thread::sleep(std::time::Duration::from_millis(300));
    wait(app.cx, "the answers", |_| ended.get() == 500);
    let batches = app.cx.update(|_, cx| Backend::of(cx).read(cx).batches()) - before;
    assert!(batches <= 5, "1,000 events were applied in {batches} steps");
}

#[test]
fn settings_changed_by_hand_meanwhile_are_kept() {
    let mut app = start(folder());
    let path = app.path().join("config/settings.toml");
    std::fs::write(&path, "editor_font = \"Menlo\"\nlater = 1\n").unwrap();
    app.keys("cmd-=");
    app.settle();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("editor_font = \"Menlo\"") && text.contains("later = 1"), "{text}");
    assert!(text.contains("editor_size = 15"), "{text}");
}
