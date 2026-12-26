# M6-5: Go to definition

- **Depends on:** M6-1
- **Owns:** A new module in `crates/sql/src/query/`, and its use in `crates/ui/src/editor/` and the workspace.

## Goal

Jump from a name to what it means.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Go to definition; Shortcuts. TRD: DEF-1 to DEF-3; CTR-1 to CTR-3.

## Build

- First, in a commit of its own: `Command::Define` and `Language::define`.
- Tables, views, routines and columns open the details panel. Aliases, CTEs and derived tables move the cursor.
- F12, and Cmd+click if the kit reports it with a text position. Settle that **Check first** and record it in the report.

## Done when

- Tests cover each kind of name in both dialects, shadowed names, and two sources that fit.
- An unknown name gives one sentence.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Finding all uses of a name.

## Report

Not started.
