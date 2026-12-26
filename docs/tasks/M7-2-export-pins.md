# M7-2: Export and pins

- **Depends on:** M6 gate
- **Owns:** `crates/app/src/results/` and `crates/ui/src/results/`, and the export command of the workspace.

## Goal

Write a result to a file in every format that copying has, and keep a result to compare it with the next.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: More export formats; Pinned results; Shortcuts. TRD: OUT-1, OUT-2, PIN-1 and PIN-2; Changes to shared contracts, `Command::ExportResult`; CTR-1 to CTR-3. In the first TRD: RES-1 to RES-6. Also "For later tasks" in [M6-4](M6-4-find-filter.md).

## Build

- First, in a commit of its own: `format` and `names` in `Command::ExportResult`, as `CopyResult` has them. Keep `view`, and `hidden` in the answer.
- Export with the writers that copying uses, in pieces, beside the target and then renamed.
- A choice of the format before the file dialog, as "Copy As…" has it.
- **Pin**, with Cmd+Option+P and in the palette. A pin shows its statement and the time of its run, keeps its order and filter, and ends with its tab or when the user closes it.
- Closing the results for the next run skips pins. The cap for all results counts them, and its message names them.

## Done when

- For every format, a test compares the bytes in the file with those on the clipboard, also with a filter, a sort, `NULL`, bytes and long values.
- A failed or cancelled export leaves the older file as it was, and no other file.
- Exporting does not build the file in memory, shown with a large result.
- Tests cover pins across runs, tabs and the 1 GB cap. Nothing is freed without asking.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Restoring pins after a restart, marking the differences between two results, and exporting rows that are not loaded.

## Report

Built on 26 Dec 2026. Choices are in `DECISIONS.md` entries 189 to 193.

- `Command::ExportResult` has `format` and `names`. The writers were there and wrote in pieces already, so clipboard and file share all of them.
- `Command::PinResult` marks a stored result. The window carries pinned results over to the next run, with their search bar, and shows a line with the time of the run and the statement above them. "Open in Tab" there opens the statement.
- The command-line tool has `run --format` and `--no-names`.

Checked:

- For all five formats, with and without names, the bytes in the file are those on the clipboard: as the server sent the rows, sorted, filtered, and with a filter that leaves nothing. The rows have `NULL`, empty texts, bytes, JSON and a text of 1.8 MB.
- An export that is stopped halfway or cannot replace its target leaves the older file and no other.
- **In pieces:** with 100,000 rows of eight columns, the growing file was looked at 100 times for each format. It was never more than 1 MB behind what had been written, for files of more than 10 MB.
- Pins across runs with rows, without rows, with an error and without a statement, across tabs, and at the limit of all results. The question names the largest three, and nothing was freed.
- `scripts/check.sh` and the lab tests pass.

Found and corrected: `INSERT` statements from PostgreSQL rows had MySQL's quotes (entry 189).

What remains open:

- While the question about memory is open, the user has to stop the query or allow more before they can close a pin.
- The line above a pinned result was looked at only as a picture (`states -- draw`), not on a real screen, nor with VoiceOver.

For later tasks:

- **M7-3:** `Page` in `crates/ui/src/results/mod.rs` has a run and a statement of its own, and the line above it is there for any result that is not from the last run.
