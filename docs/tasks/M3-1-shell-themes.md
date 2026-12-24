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

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
