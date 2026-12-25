use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[$((
            concat!("icons/", $name, ".svg"),
            include_bytes!(concat!("../assets/icons/", $name, ".svg")),
        )),*];
    };
}

// From Lucide, whose license is beside them.
icons![
    "a-large-small",
    "asterisk",
    "at-sign",
    "braces",
    "columns-3",
    "database",
    "eye",
    "key-round",
    "link",
    "list",
    "quote",
    "square-function",
    "star",
    "table-2",
    "workflow",
];

/// The icons of the kit and our own.
#[derive(Clone, Copy, Debug)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ICONS.iter().find(|(name, _)| *name == path) {
            Some((_, icon)) => Ok(Some(Cow::Borrowed(icon))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}
