# M3-1: Window shell and themes

- **Depends on:** M2 gate
- **Owns:** `crates/ui/`: app entry, layout, theme, actions, palette, menu bar, status bar and shared controls.

## Goal

The minimal window every other screen plugs into.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: User interface; Built to extend. TRD: UI layer (UI-1, UI-6, UI-7); CNC-5. The M0 trial report.

## Build

- The main window with schema, editor and results areas, resizable and restored. Placeholders for areas other tasks own, one module each.
- One action registry with name, shortcut and command. The menu bar, palette and right-click menus all read it. Include every PRD shortcut.
- Theme files with named colors: light, dark, and any in the user's themes folder. Follow the system with a manual override. An invalid file falls back with a message.
- Sizes, spacing, fonts and visible focus as the PRD specifies. Bundle an open-license monospace font and its license.
- A bridge from service events to the window, applied at most once per frame.
- A status bar showing connection, catalog age and the profile's color.

## Done when

- Interface tests without a window cover the palette, shortcuts and theme loading.
- A new theme file works without rebuilding, and `check-arch.sh` finds no color literals.
- Every action is reachable by keyboard. Screenshots of both themes are in the report.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Editor, tree, tabs and grid content.

## Report

Built in `crates/ui`: the window, themes, action registry, menu bar, command palette, status bar, shared controls and the event bridge. Placeholders stand for the tree, editor and results.

Also built in `crates/app`: `Command::File`, through which the window reaches files, session, settings and themes (M3-2), on a thread of its own.

| Light | Dark |
| --- | --- |
| ![Light theme](../reports/images/M3-1-light.png) | ![Dark theme](../reports/images/M3-1-dark.png) |

- 6 window tests and 8 unit tests pass without a screen, on the real service: palette, arrows, focus after closing, shortcuts against the PRD's table, themes, text size, layout.
- A new theme file appears in "Choose Theme" without a restart. A wrong one is named with its line or color.
- A test computes the contrast of every text color on every background it stands on, in both themes: at least 4.5:1.
- 500 commands (1,000 events) reach the window in at most 5 steps (CNC-5).
- The real binary starts, and a second launch hands over to the first and ends.
- `cargo run -p raptor-ui --example screenshots -- FOLDER` draws the window without a screen, with real fonts.

For other tasks:

- `Backend::send` starts a job and hands its events to a closure. `Backend` also emits every event.
- Add an action to `actions.rs` and a handler to a view. Menus, palette and shortcut follow. The palette shows only actions that something handles.
- Window tests use plain `#[test]`: the kit's own attribute refuses the service's threads.

Not checked by a person: dragging the window by its top strip, VoiceOver, and the look on a real screen.
