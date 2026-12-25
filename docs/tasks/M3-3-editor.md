# M3-3: Editor and live completion

- **Depends on:** M3-1
- **Owns:** `crates/ui/src/editor/`, the only place allowed to import the kit's editor types.

## Goal

Make the completion engine feel instant and correct in a real editor.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Autocomplete; Shortcuts. TRD: UI-1 to UI-5; CNC-2, CNC-3; CMP-6; Performance budgets. The M0 trial report.

## Build

- An editor wrapper with our own interface: text, cursor, selection, version, highlights and underlines.
- The popup with icon, name, type or owner, key marks and a side panel for comments. Follow the trial's finding on whether to draw our own.
- The PRD's trigger, accept and dismiss rules, including Enter on an exact match, and Tab order from UI-3.
- Gray inline text with our own delay, hidden while the popup is open.
- Requests go through `app`. Drop stale results, and update an open popup without moving the selection.
- Highlighting from our lexer if the editor allows it, unknown-name underlines, find and replace, and comment toggle.
- Record accepted items for ranking.

## Done when

- Interface tests cover each trigger and key rule, and completion while introspection is running.
- No popup appears in strings or comments, or for an outdated document.
- Key press to frame with a 2,000-line file is reported against 8 ms, with the machine named.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Tab strip and file handling.

## Report

Built: the editor wrapper (`crates/ui/src/editor/`), our own suggestion list, gray inline text without a pause, colors from our lexer, underlines for unknown names, comment toggle, find and replace (the kit's), and recording of accepted suggestions. Pictures: `docs/reports/images/M3-3-light.png` and `M3-3-dark.png`.

Measured on the owner's M3 Pro, release build, 2,000-line file, large sample schema, 696 keys 43 ms apart (`cargo run --release -p raptor-ui --example measure_typing`):

| | Median | 95% | Worst | Target |
| --- | --- | --- | --- | --- |
| Key press to frame, main thread | 4.16 ms | 5.84 ms | 7.76 ms | 8 ms |
| Key press to suggestions drawn (485 keys) | 9.14 ms | 12.31 ms | 15.72 ms | none |

These were taken without a screen. They leave out the graphics chip and the wait for the display, so they are not directly comparable with the 7.91 ms of the M0 trial, which includes submitting the frame. A visible window is still to be measured (M5-2).

Tests: 19 window tests type into the real editor with the real service and cover the triggers, the key rules, texts and comments, schemas that arrive while the list is open, and keys that come faster than answers. Unit tests cover the comment toggle, the list and how colors and underlines move.

Not tested: input methods for other scripts, VoiceOver, the mouse in the list, and scrolling to a line (M3-4 uses it first).

For other tasks:
- `SqlEditor::{new, text, version, cursor, selection, select, replace_all, insert, first_line, scroll_to, set_read_only, set_source, statements}` and `EditorEvent::{Changed, Moved}`.
- `statements()` is `None` until the last change has been looked at. M4 must wait for it before running.
- New in `app`: `Command::Inspect` and `EventKind::Inspected`. `LocalService::learn` exists for tests only.
