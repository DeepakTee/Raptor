//! Colors and sizes. Every color comes from a theme file (UI-6).

use std::sync::Arc;

use gpui_kit::{App, Global, Hsla, Pixels, Rgba, SharedString, WindowAppearance, px};
use raptor_app::{ReadSettings, ThemeFile};
use toml::Table;

/// The name in the settings that means "like the system".
pub const SYSTEM: &str = "system";
/// The height of a row in the tree, the results and lists.
pub const ROW: Pixels = px(28.);
/// How much of its label color a connection gives to the status bar.
pub const TINT: f32 = 0.1;
/// The radius of corners.
pub const CORNER: Pixels = px(6.);
/// The font that comes with the app.
pub const CODE_FONT: &str = "JetBrains Mono NL";
const SYSTEM_FONT: &str = ".SystemUIFont";

macro_rules! well_known {
    ($($name:literal => $file:literal,)*) => {
        /// Themes that people know from other editors, and their files.
        const WELL_KNOWN: &[(&str, &str)] = &[$((
            $name,
            include_str!(concat!("../assets/themes/", $file, ".toml")),
        )),*];
    };
}

// The licenses of the colors are in assets/themes/THEMES.txt.
well_known! {
    "Atom One Dark" => "atom-one-dark",
    "Atom One Light" => "atom-one-light",
    "Catppuccin Latte" => "catppuccin-latte",
    "Catppuccin Mocha" => "catppuccin-mocha",
    "Dracula" => "dracula",
    "GitHub Dark" => "github-dark",
    "GitHub Light" => "github-light",
    "Gruvbox Dark" => "gruvbox-dark",
    "Gruvbox Light" => "gruvbox-light",
    "Monokai" => "monokai",
    "Nord" => "nord",
    "Solarized Dark" => "solarized-dark",
    "Solarized Light" => "solarized-light",
    "Tokyo Night" => "tokyo-night",
    "VS Code Dark" => "vs-code-dark",
    "VS Code Light" => "vs-code-light",
}

macro_rules! colors {
    ($(#[$about:meta])* $group:ident { $($(#[$doc:meta])* $name:ident,)* }) => {
        $(#[$about])*
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $group { $($(#[$doc])* pub $name: Hsla,)* }

        impl $group {
            /// Every name that a theme file can use.
            pub const NAMES: &[&str] = &[$(stringify!($name)),*];

            fn slot(&mut self, name: &str) -> Option<&mut Hsla> {
                match name {
                    $(stringify!($name) => Some(&mut self.$name),)*
                    _ => None,
                }
            }

            /// The color with a name.
            pub fn get(&self, name: &str) -> Option<Hsla> {
                match name {
                    $(stringify!($name) => Some(self.$name),)*
                    _ => None,
                }
            }
        }
    };
}

colors!(
    /// The interface.
    Colors {
        /// Behind the editor and the results.
        background,
        /// Behind the tree and the status bar.
        panel,
        /// Behind lists that float above the rest.
        popover,
        /// Thin lines between areas.
        line,
        /// Text.
        text,
        /// Text that matters less.
        muted,
        /// The active tab, the selection and the focus.
        accent,
        /// Text on the accent color.
        on_accent,
        /// Behind what the pointer is on.
        hover,
        /// Behind what is selected.
        selection,
        /// Errors.
        error,
        /// Warnings.
        warning,
        /// Good news.
        success,
        /// The scroll bar's thumb.
        scrollbar,
        /// Behind the line with the cursor.
        current_line,
        /// Behind text that was searched for.
        found,
    }
);

colors!(
    /// Words in a query.
    Syntax {
        /// Keywords.
        keyword,
        /// Function names.
        function,
        /// Text in quotes.
        text,
        /// Numbers.
        number,
        /// Comments.
        comment,
        /// Operators.
        operator,
        /// Variables.
        variable,
        /// Names in quotes.
        quoted,
    }
);

colors!(
    /// Labels for profiles.
    Labels {
        /// Red, for production.
        red,
        /// Orange.
        orange,
        /// Yellow.
        yellow,
        /// Green.
        green,
        /// Blue.
        blue,
        /// Purple.
        purple,
        /// Gray.
        gray,
    }
);

/// A theme that can be used.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// What the user calls it: its file's name.
    pub name: SharedString,
    /// Light text on a dark background.
    pub dark: bool,
    /// The interface.
    pub colors: Colors,
    /// Words in a query.
    pub syntax: Syntax,
    /// Labels for profiles.
    pub labels: Labels,
}

impl Theme {
    /// The app's own themes, light and dark. Others are based on them.
    pub fn basic() -> [Self; 2] {
        let read = |name: &str, dark, text| {
            let empty = Self {
                name: name.to_owned().into(),
                dark,
                colors: Colors::default(),
                syntax: Syntax::default(),
                labels: Labels::default(),
            };
            // A test reads both files.
            empty.clone().filled(text).unwrap_or(empty)
        };
        [
            read("light", false, include_str!("../assets/themes/light.toml")),
            read("dark", true, include_str!("../assets/themes/dark.toml")),
        ]
    }

    /// Every theme that comes with the app.
    pub fn built_in() -> Vec<Self> {
        let known = WELL_KNOWN.iter().filter_map(|(name, text)| {
            // A test reads them all.
            Self::read(&ThemeFile { name: (*name).into(), text: (*text).into() }).ok()
        });
        Self::basic().into_iter().chain(known).collect()
    }

    /// Reads a user's theme file. An error is a sentence for the user.
    pub fn read(file: &ThemeFile) -> Result<Self, String> {
        let wrong = |what: String| format!("The theme {} is not used: {what}.", file.name);
        let table: Table = file.text.parse().map_err(|error: toml::de::Error| {
            let start = error.span().map_or(0, |span| span.start);
            let line = file.text.get(..start).map_or(1, |before| before.matches('\n').count() + 1);
            wrong(format!("line {line} makes no sense"))
        })?;
        let dark = match table.get("appearance").and_then(toml::Value::as_str) {
            Some("light") => false,
            Some("dark") => true,
            _ => return Err(wrong("appearance must be \"light\" or \"dark\"".into())),
        };
        let [light, night] = Self::basic();
        let base = Self { name: file.name.clone().into(), ..if dark { night } else { light } };
        base.filled(&file.text).map_err(wrong)
    }

    fn filled(mut self, text: &str) -> Result<Self, String> {
        let table: Table = text.parse().map_err(|_| "it is no TOML file".to_owned())?;
        for (group, values) in &table {
            let Some(values) = values.as_table() else { continue };
            for (name, value) in values {
                let slot = match group.as_str() {
                    "colors" => self.colors.slot(name),
                    "syntax" => self.syntax.slot(name),
                    "labels" => self.labels.slot(name),
                    _ => return Err(format!("there is no group {group}")),
                };
                let slot = slot.ok_or_else(|| format!("there is no color {group}.{name}"))?;
                let color = value.as_str().and_then(|text| Rgba::try_from(text).ok());
                *slot = color.ok_or_else(|| format!("{group}.{name} is no color"))?.into();
            }
        }
        Ok(self)
    }
}

/// How everything looks now.
#[derive(Clone, Debug)]
pub struct Look {
    /// The theme in use.
    pub theme: Arc<Theme>,
    /// The size of the interface's text.
    pub size: Pixels,
    /// The size of the text in the editor and the results.
    pub code_size: Pixels,
    /// The font of the editor and the results.
    pub code_font: SharedString,
}

impl Global for Look {}

/// Shorter access to the look.
pub trait ActiveLook {
    /// How everything looks now.
    fn look(&self) -> &Look;
    /// The interface's colors.
    fn colors(&self) -> &Colors {
        &self.look().theme.colors
    }
}

impl ActiveLook for App {
    fn look(&self) -> &Look {
        self.global::<Look>()
    }
}

/// Every theme that can be chosen, and what is wrong with the others.
pub fn available(files: &[ThemeFile]) -> (Vec<Theme>, Vec<String>) {
    let mut themes = Theme::built_in();
    let mut problems = Vec::new();
    for file in files {
        match Theme::read(file) {
            Ok(theme) => {
                // The user's own file wins over a built-in theme of that name.
                themes.retain(|other| other.name != theme.name);
                themes.push(theme);
            }
            Err(problem) => problems.push(problem),
        }
    }
    (themes, problems)
}

/// Chooses a theme. `None` if there is none of that name.
fn choose(themes: Vec<Theme>, name: &str, dark: bool) -> Option<Theme> {
    let name = match name {
        SYSTEM if dark => "dark",
        SYSTEM => "light",
        name => name,
    };
    themes.into_iter().find(|theme| theme.name == name)
}

/// Makes everything look as the settings say. Returns what the user should know.
pub fn apply(read: &ReadSettings, appearance: WindowAppearance, cx: &mut App) -> Option<String> {
    let dark = matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark);
    let (themes, mut problems) = available(&read.themes);
    let settings = &read.settings;
    problems.splice(0..0, read.problem.clone());
    let theme = choose(themes, &settings.theme, dark).unwrap_or_else(|| {
        if problems.is_empty() {
            problems.push(format!("There is no theme called {}.", settings.theme));
        }
        let [light, night] = Theme::basic();
        if dark { night } else { light }
    });
    let font = settings.editor_font.trim();
    let size =
        |size: f32, usual: f32| px(if size.is_finite() { size.clamp(9., 32.) } else { usual });
    let look = Look {
        theme: Arc::new(theme),
        size: size(settings.interface_size, 13.),
        code_size: size(settings.editor_size, 14.),
        code_font: if font.is_empty() { CODE_FONT.into() } else { font.to_owned().into() },
    };
    install(look, cx);
    problems.into_iter().next()
}

/// Hands our colors to the kit, whose components have themes of their own.
fn install(look: Look, cx: &mut App) {
    use gpui_kit::component::{Theme as Kit, ThemeMode};

    let mode = if look.theme.dark { ThemeMode::Dark } else { ThemeMode::Light };
    Kit::change(mode, None, cx);
    let look_for_kit = look.clone();
    Kit::update(cx, move |kit| {
        let Look { theme, size, code_size, code_font } = look_for_kit;
        let c = theme.colors;
        kit.font_family = SYSTEM_FONT.into();
        kit.font_size = size;
        kit.mono_font_family = code_font;
        kit.mono_font_size = code_size;
        (kit.radius, kit.radius_lg, kit.shadow, kit.focus_ring) = (CORNER, CORNER, false, false);
        let k = &mut kit.colors;
        for (slot, color) in [
            (&mut k.background, c.background),
            (&mut k.foreground, c.text),
            (&mut k.muted, c.hover),
            (&mut k.muted_foreground, c.muted),
            (&mut k.accent, c.hover),
            (&mut k.accent_foreground, c.text),
            (&mut k.border, c.line),
            (&mut k.input, c.line),
            (&mut k.caret, c.accent),
            (&mut k.ring, c.accent),
            (&mut k.selection, c.selection),
            (&mut k.popover, c.popover),
            (&mut k.popover_foreground, c.text),
            (&mut k.primary, c.accent),
            (&mut k.primary_foreground, c.on_accent),
            (&mut k.secondary, c.hover),
            (&mut k.secondary_foreground, c.text),
            (&mut k.danger, c.error),
            (&mut k.warning, c.warning),
            (&mut k.success, c.success),
            (&mut k.drag_border, c.accent),
            (&mut k.scrollbar_thumb, c.scrollbar),
            (&mut k.scrollbar_thumb_hover, c.muted),
            (&mut k.table, c.background),
            (&mut k.table_head, c.background),
            (&mut k.table_head_foreground, c.muted),
            (&mut k.table_hover, c.hover),
            (&mut k.table_active, c.selection),
            (&mut k.table_active_border, c.accent),
            (&mut k.table_even, c.background),
            (&mut k.table_row_border, c.line),
            (&mut k.list, c.background),
            (&mut k.list_hover, c.hover),
            (&mut k.list_active, c.selection),
            (&mut k.list_active_border, c.accent),
        ] {
            *slot = color;
        }
        k.scrollbar = kit.transparent;
        let mut highlight = (*kit.highlight_theme).clone();
        highlight.style.editor_background = Some(c.background);
        highlight.style.editor_foreground = Some(c.text);
        highlight.style.editor_active_line = Some(c.current_line);
        highlight.style.editor_line_number = Some(c.muted);
        highlight.style.editor_active_line_number = Some(c.text);
        kit.highlight_theme = Arc::new(highlight);
    });
    cx.set_global(look);
}

/// Loads the bundled fonts. Without them the system's take their place.
pub fn add_fonts(cx: &App) {
    let fonts: [&'static [u8]; 3] = [
        include_bytes!("../assets/fonts/JetBrainsMonoNL-Regular.ttf"),
        include_bytes!("../assets/fonts/JetBrainsMonoNL-Bold.ttf"),
        include_bytes!("../assets/fonts/JetBrainsMonoNL-Italic.ttf"),
    ];
    let _ = cx.text_system().add_fonts(fonts.map(Into::into).to_vec());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, text: &str) -> ThemeFile {
        ThemeFile { name: name.into(), text: text.into() }
    }

    /// Relative luminance, as the accessibility guidelines define it.
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let light = |color: Hsla| {
            let color = Rgba::from(color);
            let part = |c: f32| {
                if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(color.r) + 0.7152 * part(color.g) + 0.0722 * part(color.b)
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn built_in_themes_are_complete_and_readable() {
        let example = file("dusk", include_str!("../../../docs/themes/dusk.toml"));
        let example = Theme::read(&example).unwrap();
        assert_eq!(Theme::built_in().len(), 2 + WELL_KNOWN.len(), "a file cannot be read");
        for (name, text) in WELL_KNOWN {
            // What is left out would come from another theme.
            for color in [Colors::NAMES, Syntax::NAMES, Labels::NAMES].concat() {
                assert!(text.contains(&format!("\n{color} = ")), "{name} has no {color}");
            }
        }
        for theme in Theme::built_in().into_iter().chain([example]) {
            let c = theme.colors;
            let empty = Hsla::default();
            let names = Colors::NAMES.iter().map(|n| (n, c.get(n)));
            let names = names.chain(Syntax::NAMES.iter().map(|n| (n, theme.syntax.get(n))));
            for (name, color) in names.chain(Labels::NAMES.iter().map(|n| (n, theme.labels.get(n))))
            {
                assert_ne!(color, Some(empty), "{} has no {name}", theme.name);
            }
            let mut pairs = vec![(c.on_accent, c.accent), (c.accent, c.background)];
            for back in [c.background, c.panel, c.popover, c.hover, c.selection, c.current_line] {
                pairs.push((c.text, back));
            }
            for back in [c.background, c.panel, c.popover, c.hover] {
                pairs.extend([
                    (c.muted, back),
                    (c.error, back),
                    (c.warning, back),
                    (c.success, back),
                ]);
            }
            for name in Syntax::NAMES {
                let color = theme.syntax.get(name).unwrap();
                pairs.extend([(color, c.background), (color, c.current_line)]);
            }
            for name in Labels::NAMES {
                let label = theme.labels.get(name).unwrap();
                pairs.push((label, c.panel));
                // The status bar has a tint of the label.
                let bar = c.panel.blend(label.opacity(TINT));
                pairs.extend([c.text, c.error, c.warning].map(|front| (front, bar)));
            }
            for (front, back) in pairs {
                let found = contrast(front, back);
                assert!(found >= 4.5, "{}: {found:.2} {front:?} on {back:?}", theme.name);
            }
        }
    }

    #[test]
    fn a_users_theme_needs_only_what_it_changes() {
        let text = "appearance = \"dark\"\n[colors]\naccent = \"#ff8800\"\n";
        let theme = Theme::read(&file("night", text)).unwrap();
        let [_, dark] = Theme::basic();
        assert_ne!(theme.colors.accent, dark.colors.accent);
        assert_eq!(theme.colors.text, dark.colors.text);
        let (themes, problems) = available(&[file("night", text), file("light", text)]);
        assert!(problems.is_empty());
        let names: Vec<_> = themes.iter().map(|t| &*t.name).collect();
        assert_eq!(names[0], "dark");
        assert!(names.ends_with(&["night", "light"]), "a file replaces a built-in theme");
        assert!(choose(themes.clone(), SYSTEM, true).unwrap().name == "dark");
        assert!(choose(themes, "none", true).is_none());
    }

    #[test]
    fn a_wrong_file_is_explained() {
        for (text, expected) in [
            ("[colors]", "appearance must be"),
            ("appearance = \"dark\"\n[colors\n", "line 2"),
            ("appearance = \"dark\"\n[colors]\nacent = \"#ffffff\"", "no color colors.acent"),
            ("appearance = \"dark\"\n[colors]\naccent = \"blue\"", "colors.accent is no color"),
            ("appearance = \"dark\"\n[colours]\naccent = \"#ffffff\"", "no group colours"),
        ] {
            let error = Theme::read(&file("mine", text)).unwrap_err();
            assert!(error.contains("mine") && error.contains(expected), "{error}");
        }
    }
}
