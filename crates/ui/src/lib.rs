//! The Raptor window. Draws state and sends commands; holds no business rules.
#![warn(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod actions;
mod assets;
pub mod backend;
pub mod connections;
pub mod controls;
pub mod dialog;
pub mod editor;
pub mod favorites;
mod fonts;
pub mod picker;
pub mod results;
pub mod schema_tree;
pub mod status;
pub mod tabs;
pub mod theme;
pub mod values;
pub mod workspace;

pub use assets::Assets;

use std::{path::PathBuf, sync::Arc};

use gpui_kit::{
    App, AppContext as _, Entity,
    base::{ReduceMotionPreference, set_reduce_motion_preference},
};
use raptor_app::{
    Command, EventKind, FileCommand, FileEvent, Folders, Instance, LocalService, PRODUCT_NAME,
    Setup,
};

use crate::{backend::Backend, tabs::TabStrip, workspace::Workspace};

/// Prepares fonts, shortcuts and menus, and connects to the service. The kit
/// must be initialized.
pub fn init(service: Arc<LocalService>, cx: &mut App) {
    theme::add_fonts(cx);
    theme::apply(&Default::default(), cx.window_appearance(), cx);
    // The kit fades scrollbars slowly. Nothing here moves by itself.
    set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx);
    actions::install(cx);
    picker::init(cx);
    favorites::init(cx);
    values::init(cx);
    editor::init(cx);
    dialog::init(cx);
    connections::init(cx);
    schema_tree::init(cx);
    results::init(cx);
    // The window's own handler comes first and writes everything.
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

/// The file of a `file://` address, as the Finder sends it.
fn file_of(url: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt as _;
    let mut rest = url.strip_prefix("file://")?.strip_prefix("localhost").unwrap_or(&url[7..]);
    let mut path = Vec::with_capacity(rest.len());
    while let Some((before, after)) = rest.split_once('%') {
        path.extend(before.bytes());
        path.push(u8::from_str_radix(after.get(..2)?, 16).ok()?);
        rest = &after[2..];
    }
    path.extend(rest.bytes());
    let path = PathBuf::from(std::ffi::OsString::from_vec(path));
    path.is_absolute().then_some(path)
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
    let from_finder = called.clone();
    let _ = instance.listen(move |files| {
        let _ = called.try_send(files);
    });
    let service = Arc::new(LocalService::new(Setup::of_user().map_err(cannot)?));
    let app = gpui_kit::application().with_assets(Assets);
    app.on_open_urls(move |urls| {
        let _ = from_finder.try_send(urls.iter().filter_map(|url| file_of(url)).collect());
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        init(service, cx);
        let opened = move |view: Entity<Workspace>, cx: &mut App| {
            cx.activate(true);
            let tabs = view.read(cx).tabs().clone();
            TabStrip::open_files(&tabs, files, cx);
            cx.spawn(async move |cx| {
                while let Ok(files) = calls.recv().await {
                    cx.update(|cx| {
                        cx.activate(true);
                        TabStrip::open_files(&tabs, files, cx);
                    });
                }
            })
            .detach();
        };
        open_window(opened, cx);
    });
    drop(instance);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::file_of;

    #[test]
    fn addresses_from_the_finder_become_files() {
        let path = |url| file_of(url).map(|path| path.to_str().unwrap().to_owned());
        assert_eq!(path("file:///a/b%20c.sql").unwrap(), "/a/b c.sql");
        assert_eq!(path("file:///caf%C3%A9.sql").unwrap(), "/café.sql");
        for wrong in ["https://a.b/c.sql", "file://relative.sql", "file:///a%2", "file:///%zz"] {
            assert_eq!(path(wrong), None, "{wrong}");
        }
    }
}
