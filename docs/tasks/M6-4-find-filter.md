# M6-4: Find and filter

- **Depends on:** M6-1
- **Owns:** `crates/app/src/results/` and `crates/ui/src/results/`.

## Goal

Find rows in what is loaded, without running anything again.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Find and filter in results; Shortcuts. TRD: FND-1 to FND-5; Performance budgets. In the first TRD: RES-1 to RES-5.

## Build

- First, in a commit of its own: `Command::SearchResult` and `Command::FilterResult`.
- Search in the background over the stored bytes, which can be cancelled and goes on with rows that arrive later.
- A filter as a row order with rows left out. It combines with sorting.
- The search bar with the number of matches, next, previous, Filter and Filter by This Value.
- Copy and export take what is shown, and say so.

## Done when

- Searching and filtering 100,000 rows of 12 columns takes 200 ms or less, measured, and does not block typing.
- Tests cover `NULL`, bytes, long values, sorted results, limited results and rows that arrive later.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Filters that run on the server.

## Report

Not started.
