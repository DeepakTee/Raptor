# Themes and fonts

Raptor comes with its own `light` and `dark` theme, which follow the system, and these: Atom One Dark and Light, Catppuccin Latte and Mocha, Dracula, GitHub Dark and Light, Gruvbox Dark and Light, Monokai, Nord, Solarized Dark and Light, Tokyo Night, and VS Code Dark and Light (the colors of the Monaco editor). Choose one with **Choose Theme…** in the command palette (`⇧⌘P`) or the Raptor menu.

**Choose Font…** changes the font of the editor and the results. It lists the fixed-width fonts that are installed on the Mac, so install a font to add it. Another font can be named in `editor_font` in `settings.toml`.

## Your own theme

A theme is a TOML file. Put it into `~/Library/Application Support/Raptor/config/themes/` and choose it with **Choose Theme…** in the command palette (`⇧⌘P`). Nothing has to be built or installed. The file's name, without `.toml`, is the theme's name. A file with the name of a built-in theme, such as `light.toml`, replaces it.

[dusk.toml](dusk.toml) is an example. The built-in themes list every color: [light.toml](../../crates/ui/assets/themes/light.toml) and [dark.toml](../../crates/ui/assets/themes/dark.toml).

## Format

- `appearance` is required, and is `"light"` or `"dark"`. Colors that a file leaves out come from the built-in theme with that appearance.
- Colors are written as `"#rrggbb"`, or `"#rrggbbaa"` with transparency.
- An unknown name or a wrong color is not ignored. Raptor says what is wrong and uses a built-in theme.

| Group | Colors |
| --- | --- |
| `[colors]` | `background`, `panel` (tree and status bar), `popover` (lists and dialogs), `line`, `text`, `muted`, `accent`, `on_accent` (text on the accent), `hover`, `selection`, `error`, `warning`, `success`, `scrollbar`, `current_line`, `found` (search results) |
| `[syntax]` | `keyword`, `function`, `text`, `number`, `comment`, `operator`, `variable`, `quoted` (names in backticks) |
| `[labels]` | `red`, `orange`, `yellow`, `green`, `blue`, `purple`, `gray`: the labels of connections. A light tint of the label colors the status bar |

Keep text at a contrast of at least 4.5:1. A test checks this for the built-in themes and the example, but nothing checks your own file.
