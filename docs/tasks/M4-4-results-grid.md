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

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
