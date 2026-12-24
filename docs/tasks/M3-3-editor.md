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

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
