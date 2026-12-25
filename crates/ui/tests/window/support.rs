//! A window without a screen, on the real service and a folder of its own.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{Entity, TestAppContext, VisualTestContext, test::TestWindowExt as _};
use raptor_app::{Folders, LocalService, Setup};
use raptor_ui::{backend::Backend, workspace::Workspace};
use tempfile::TempDir;

pub struct App {
    pub root: TempDir,
    pub view: Entity<Workspace>,
    pub cx: &'static mut VisualTestContext,
}

/// Runs what is ready until `done` says so. The service has threads of its own,
/// so this waits in real time.
pub fn wait(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Starts the app on a folder, which may hold files from an earlier start.
pub fn start(root: TempDir) -> App {
    start_with(root, Setup::default())
}

/// The same, with other databases or passwords. The kit's own test attribute
/// refuses threads that it does not know, so this makes its context itself.
pub fn start_with(root: TempDir, setup: Setup) -> App {
    let cx = TestAppContext::single();
    let folders = Some(Folders::inside(root.path()).unwrap());
    let service = Arc::new(LocalService::new(Setup { folders, ..setup }));
    let opened = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = opened.clone();
    cx.update(|cx| {
        gpui_kit::init(cx);
        raptor_ui::init(service, cx);
        raptor_ui::open_window(move |view, _| *slot.borrow_mut() = Some(view), cx);
    });
    let begin = Instant::now();
    while opened.borrow().is_none() {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(10));
        assert!(begin.elapsed() < Duration::from_secs(20), "the window did not open");
        std::thread::sleep(Duration::from_millis(1));
    }
    let view = opened.borrow_mut().take().unwrap();
    let window = cx.windows()[0];
    let cx = VisualTestContext::from_window(window, &cx).into_mut();
    let mut app = App { root, view, cx };
    app.wait("a tab", |view, cx| view.editor(cx).is_some());
    app.draw();
    app
}

impl App {
    pub fn keys(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.cx.update(|window, cx| window.press(key, cx));
            self.cx.run_until_parked();
            self.draw();
        }
    }

    pub fn type_text(&mut self, text: &str) {
        for letter in text.chars() {
            self.cx.simulate_input(&letter.to_string());
            self.cx.run_until_parked();
            self.draw();
        }
    }

    /// Draws a frame, as the display would.
    pub fn draw(&mut self) {
        self.cx.update(|window, cx| window.render_frame(cx));
        self.cx.run_until_parked();
    }

    pub fn wait(&mut self, what: &str, mut done: impl FnMut(&Workspace, &gpui_kit::App) -> bool) {
        let view = self.view.clone();
        wait(self.cx, what, |cx| view.read_with(cx, |view, cx| done(view, cx)));
    }

    /// Lets the layout be written, and waits until the files have it.
    pub fn settle(&mut self) {
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(Duration::from_secs(2));
        self.cx.run_until_parked();
        self.wait("files", |_, cx| !Backend::of(cx).read(cx).is_busy());
    }

    /// The text of the tab in front.
    pub fn text(&mut self) -> String {
        self.view.read_with(self.cx, |view, cx| view.editor(cx).unwrap().read(cx).text(cx))
    }

    /// The question that is open, and its buttons.
    pub fn question(&mut self) -> Option<(String, Vec<String>)> {
        self.view.read_with(self.cx, |view, cx| {
            let dialog = view.dialog()?.read(cx);
            let labels = dialog.labels().iter().map(ToString::to_string).collect();
            Some((dialog.title().to_string(), labels))
        })
    }

    pub fn titles(&mut self) -> Vec<String> {
        self.view.read_with(self.cx, |view, cx| view.tabs().read(cx).titles())
    }

    pub fn labels(&mut self) -> Vec<String> {
        self.view.read_with(self.cx, |view, cx| {
            let picker = view.picker().expect("a list is open").read(cx);
            picker.labels().iter().map(ToString::to_string).collect()
        })
    }

    pub fn is_picking(&mut self) -> bool {
        self.view.read_with(self.cx, |view, _| view.picker().is_some())
    }

    pub fn told(&mut self) -> Option<String> {
        self.view.read_with(self.cx, |view, _| view.told().map(|text| text.to_string()))
    }

    pub fn path(&self) -> &Path {
        self.root.path()
    }
}
