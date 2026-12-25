//! The Raptor window. Draws state and sends commands; holds no business rules.
#![warn(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod actions;
mod assets;
pub mod backend;
pub mod controls;
pub mod editor;
pub mod picker;
mod results;
pub mod status;
pub mod theme;
mod tree;
pub mod workspace;

pub use assets::Assets;

use std::{path::PathBuf, sync::Arc};

use gpui_kit::{App, AppContext as _, Entity};
use raptor_app::{
    Command, EventKind, FileCommand, FileEvent, Folders, Instance, LocalService, PRODUCT_NAME,
    Setup,
};

use crate::{backend::Backend, workspace::Workspace};

/// Prepares fonts, shortcuts and menus, and connects to the service. The kit
/// must be initialized.
pub fn init(service: Arc<LocalService>, cx: &mut App) {
    theme::add_fonts(cx);
    theme::apply(&Default::default(), cx.window_appearance(), cx);
    actions::install(cx);
    picker::init(cx);
    editor::init(cx);
    cx.on_action(|_: &actions::Quit, cx| cx.quit());
    cx.on_action(|_: &actions::Hide, cx| cx.hide());
    Backend::start(service, cx);
}

/// Opens the window once the last session is read. `opened` gets its content.
pub fn open_window(opened: impl FnOnce(Entity<Workspace>, &mut App) + 'static, cx: &mut App) {
    let mut opened = Some(opened);
    let mut found = None;
    let mut problem = None;
    Backend::send(cx, Command::File(FileCommand::Restore), move |event, cx| {
        match event {
            EventKind::File(FileEvent::Restored(restored)) => {
                found = Some(*restored);
                return;
            }
            EventKind::Failed(error) => problem = Some(error.to_string()),
            _ => {}
        }
        let (restored, problem) = (found.take().unwrap_or_default(), problem.take());
        let Some(opened) = opened.take() else { return };
        let options = workspace::window_options(&restored.session, cx);
        let window = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Workspace::new(restored, window, cx))
        });
        cx.spawn(async move |cx| {
            let Ok((_, view)) = window.await else { return };
            cx.update(|cx| {
                if let Some(problem) = problem {
                    view.update(cx, |view, cx| view.tell(problem, cx));
                }
                opened(view, cx);
            });
        })
        .detach();
    });
}

/// Runs the app until the user quits it.
pub fn run() -> Result<(), String> {
    let cannot = |error: std::io::Error| format!("{PRODUCT_NAME} cannot start: {error}");
    let folders = Folders::for_app(PRODUCT_NAME).map_err(cannot)?;
    // Paths relative to the terminal it was started from.
    let files: Vec<PathBuf> =
        std::env::args_os().skip(1).filter_map(|path| std::path::absolute(path).ok()).collect();
    let Some(instance) = Instance::claim(&folders, &files).map_err(cannot)? else {
        // The one that runs already comes to the front.
        return Ok(());
    };
    raptor_app::record_crashes(&folders);
    let (called, calls) = async_channel::unbounded();
    let _ = instance.listen(move |files| {
        let _ = called.try_send(files);
    });
    let service = Arc::new(LocalService::new(Setup::of_user().map_err(cannot)?));
    gpui_kit::application().with_assets(Assets).run(move |cx| {
        gpui_kit::init(cx);
        init(service, cx);
        open_window(|_, cx| cx.activate(true), cx);
        cx.spawn(async move |cx| {
            while let Ok(_files) = calls.recv().await {
                cx.update(|cx| cx.activate(true));
            }
        })
        .detach();
    });
    drop(instance);
    Ok(())
}
