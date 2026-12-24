# M3-4: Tabs and session restore

- **Depends on:** M3-1, M3-2
- **Owns:** The document and tab modules of `crates/app/`, `crates/ui/src/tabs/`.

## Goal

Every tab is a file, and everything is still there after a crash.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Tabs and .sql files; Sessions. TRD: Files and persistence; CNC-6.

## Build

- Tab state in `app`: scratch or saved, path, unsaved mark, version, profile, schema and cursor.
- Each row of the PRD's tab table, plus reorder, close others, reopen closed, drag and drop, and keyboard switching.
- Dialogs for unsaved changes, outside changes, folders that cannot be written and invalid UTF-8. The rules live in `app`; the window only asks.
- Opening the same file twice focuses the existing tab, including through a link.
- Session restore with no results and nothing run. If restore fails, open with what can be recovered and say so.
- Tab connection stored in app state, never in the `.sql` file. Provide the check that M4 uses before closing a tab with an open transaction.
- Agree the small editor interface with M3-3; use a stub until it merges.

## Done when

- Each table row and dialog has a test through `app`, without a window.
- A scripted force-quit during continuous typing loses at most 1 second.
- Launch with 10 tabs is measured against 500 ms.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Running queries.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
