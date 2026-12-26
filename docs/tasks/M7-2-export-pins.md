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

Not started.
