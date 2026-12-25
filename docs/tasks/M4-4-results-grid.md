# M4-4: Results grid

- **Depends on:** M4-3
- **Owns:** `crates/ui/src/results/` (the only place allowed to import the kit's table types), plus run controls.

## Goal

Read results quickly and trust what is shown.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Running; Results; Visual rules; Shortcuts. TRD: UI-1; CNC-4, CNC-5; Performance budgets.

## Build

- A table wrapper with our own interface, drawing only visible cells from the result store.
- One tab per result set with rows, time and warnings; affected counts for statements without rows. Rows appear as they arrive.
- Null shown differently from an empty string. Long cells cut short, with a side viewer that indents JSON without changing the stored value.
- Cell, row and range selection; copy in each format; CSV export; sort by header, labeled when the result is limited.
- One Run and Cancel button, a brief highlight of what ran, a limit picker, and an error underline at the server's position.
- Prompts for unsafe writes, slow cancels, memory limits, loading all rows and closing a tab with an open transaction.

## Done when

- Interface tests cover streaming, sorting, selection, copying and each prompt.
- Scrolling 100,000 rows is measured against 60 frames per second, with the machine named.
- Everything works by keyboard.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Editing cells and charts.

## Report

Built: `crates/ui/src/results/` (the grid, its selection, the side viewer, tabs, messages and the bar) and `crates/ui/src/workspace/run.rs` (run, cancel, limits and the prompts). `results/grid.rs` is the only file that imports the kit's table.

Tests: 25 window tests in `crates/ui/tests/window/results.rs` with a server in memory, for streaming, cancelling, sorting, selecting and copying by key and by mouse, the viewer, the error underline, and each prompt: writes to every row, a cancel without effect, memory, loading all rows, and ending a session with a transaction or a running statement by closing a tab, changing its connection, disconnecting and quitting. 5 unit tests for the selection, the wording and the viewer.

Measured on the owner's MacBook Pro (M3 Pro), release build, 100,000 rows of 12 columns in a window of 1440 × 900 (`cargo run --release -p raptor-ui --example measure_results`). Time of the main thread for one frame; 60 frames per second allow 16.7 ms:

| Action | Median | 95% | Worst |
| --- | --- | --- | --- |
| Move down a row | 1.54 ms | 1.78 ms | 2.73 ms |
| Page down | 1.78 ms | 1.99 ms | 3.47 ms |
| Page down, everything selected | 1.78 ms | 1.88 ms | 2.40 ms |
| Scroll with the wheel | 2.75 ms | 2.93 ms | 6.36 ms |

This leaves out the graphics chip and the display, because it draws without a screen. M5-2 measures a visible window.

Not tested: the save dialog for the CSV file, right-click menus and VoiceOver. 5 more tests drive the window with real servers (`crates/ui/tests/lab/`, run by `scripts/db-tests.sh`). The kit places rows with 32-bit numbers, so past about 600,000 rows scrolling is off by a pixel or more; no value is affected.

For other tasks: `Status` has `transaction`. `TabStrip` emits `Closed`. `Ask::Running` is new in `app`. `SampleState::stubborn` makes the server in memory ignore cancels. Decisions 97 to 103.
