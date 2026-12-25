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

Built: `crates/app/src/tabs.rs` with every rule, the tab strip (`crates/ui/src/tabs/`), a general question dialog (`crates/ui/src/dialog.rs`), opening from the panel, by dropping, from the Finder and from a second start, session restore, and writing everything before the app ends.

Measured on the owner's M3 Pro:

| | Result | Target |
| --- | --- | --- |
| Lost text when killed while typing without a pause (3 kills) | 391, 838 and 371 ms | 1 s |
| Launch with 10 tabs, start of `main` to first frame (20 launches, release build) | median 49 ms, 95% 53 ms, worst 74 ms | 500 ms |

The launch was measured without a screen (`cargo run --release -p raptor-ui --example measure_launch`), so loading the program and opening the real window are not included. M5-2 measures that.

Tests: 20 through `app` without a window, for each row of the PRD's table and each dialog; 6 with the window, for keys, panels, dropping, changes by other programs and quitting.

Not tested: dragging a tab with the mouse, the right-click menu, opening from the Finder (needs the app bundle of M5-3), and quitting at logout, where the system gives 200 ms.

For other tasks:
- M4 tells `Tabs::set_transaction` about an open transaction. Closing then asks. **Quitting does not ask about a transaction yet; M4-3 must decide that.**
- `TabStrip::connect` sets the connection and schema of the tab in front. It emits `TabsEvent::Front`.
- `Workspace::ask` shows any question. Use it for host keys and passwords.
- `SaveText` has a new field `others`, and `SaveProblem` a new value `OpenElsewhere`.
