//! How long the app needs from the start of `main` to its first frame with text,
//! with 10 tabs from the last time, one of them with 2,000 lines. Without a
//! screen, so opening the real window is not included. Each round is a process
//! of its own:
//! `cargo run --release -p raptor-ui --example measure_launch`

use std::{
    path::Path,
    process::Command as Program,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AppContext as _, HeadlessAppContext, base::Root, px, size, test::TestWindowExt as _,
};
use raptor_app::{
    Actor, Command, EventKind, FileCommand, FileEvent, Folders, KeepText, Limits, LocalService,
    Request, Restored, Service as _, SessionState, Setup, TabState,
};
use raptor_ui::workspace::Workspace;

const ROUNDS: usize = 20;

fn service(root: &Path) -> LocalService {
    let folders = Some(Folders::inside(root).expect("folders"));
    LocalService::new(Setup { folders, ..Setup::default() })
}

fn ask(service: &LocalService, command: FileCommand) -> Option<FileEvent> {
    let events = service.events();
    let command = Command::File(command);
    service.submit(Request { actor: Actor::User, command, limits: Limits::default() });
    let mut answer = None;
    while let Some(event) = events.next_blocking() {
        match event.kind {
            EventKind::File(event) => answer = Some(event),
            EventKind::Finished { .. } => break,
            EventKind::Failed(error) => panic!("{error}"),
            _ => {}
        }
    }
    answer
}

fn prepare(root: &Path) {
    let service = service(root);
    let mut session = SessionState { active: 9, ..SessionState::default() };
    for tab in 0..10 {
        let Some(FileEvent::Opened(file)) = ask(&service, FileCommand::NewScratch) else {
            panic!("no file")
        };
        let text = "SELECT id, name FROM customers WHERE id = 1;\n".repeat(200 * (tab + 1));
        let keep =
            KeepText { path: file.path.clone(), text, format: file.format, based_on: file.stamp };
        ask(&service, FileCommand::Keep(keep));
        session.tabs.push(TabState { file: file.path, cursor: 100, ..TabState::default() });
    }
    ask(&service, FileCommand::SaveSession(Box::new(session)));
}

fn launch(root: &Path, start: Instant) {
    let service = service(root);
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(raptor_ui::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    let Some(FileEvent::Restored(restored)) = ask(&service, FileCommand::Restore) else {
        panic!("nothing was restored")
    };
    let restored: Restored = *restored;
    assert_eq!(restored.files.len(), 10);
    cx.update(|cx| {
        gpui_kit::init(cx);
        raptor_ui::init(Arc::new(service), cx);
    });
    let window = cx
        .open_window(size(px(1200.), px(800.)), |window, cx| {
            let view = cx.new(|cx| Workspace::new(restored, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        })
        .expect("a window");
    let _ = cx.update_window(window.into(), |_, window, cx| window.render_frame(cx));
    println!("{}", start.elapsed().as_micros());
}

fn main() {
    let start = Instant::now();
    if let Some(root) = std::env::args_os().nth(1) {
        return launch(Path::new(&root), start);
    }
    let root = tempfile::tempdir().expect("a folder");
    prepare(root.path());
    let own = std::env::current_exe().expect("this program");
    let mut times: Vec<_> = (0..ROUNDS)
        .map(|_| {
            let output = Program::new(&own).arg(root.path()).output().expect("a round");
            let text = String::from_utf8_lossy(&output.stdout);
            let micros = text
                .trim()
                .parse()
                .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
            Duration::from_micros(micros)
        })
        .collect();
    times.sort_unstable();
    let ms = |at: usize| times[at].as_secs_f64() * 1000.;
    println!(
        "10 tabs, {ROUNDS} launches: median {:.0} ms, 95% {:.0} ms, worst {:.0} ms",
        ms(ROUNDS / 2),
        ms(ROUNDS * 95 / 100 - 1),
        ms(ROUNDS - 1)
    );
}
