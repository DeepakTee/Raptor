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

Built on 26 Dec 2026. Choices are in `DECISIONS.md` entries 169 to 176.

- `Command::SearchResult` and `Command::FilterResult`, with the answers `Searched` and `Arranged`, came first in a commit of their own.
- `crates/app/src/results/find.rs` searches and keeps a bit for each matching cell. `view.rs` is the order and filter of one moment.
- The bar is `crates/ui/src/results/search.rs`: Cmd+F in the results, Enter and Shift+Enter, Filter, Filter by This Value, and Close or Escape. While a plan or the messages are in front, Cmd+F says that there are no rows to search.
- Copy, copy as and export take the rows that are shown, and say how many the filter hides.

Measured on the M3 Pro, release build, 100,000 rows of 12 columns, 20 rounds each, from the command to its last event (`cargo run --release -p raptor-app --features samples --example measure_find`). The target is 200 ms:

| What | Short values, 19.8 MB | Texts of 500 letters, not all ASCII, 146 MB |
| --- | --- | --- |
| Search, slowest text | median 2.6 ms, worst 5.4 ms | median 78 ms, worst 83 ms |
| Filter by a text | median 2.5 ms, worst 3.5 ms | median 41 ms, worst 47 ms |
| Filter by a value | median 0.6 ms, worst 0.6 ms | median 0.7 ms, worst 0.8 ms |
| Filter of a sorted result | median 2.4 ms, worst 2.5 ms | median 30 ms, worst 35 ms |

This uses half of the processor's cores. Reading a screen of cells meanwhile took 0.9 ms at worst for short values and 10.9 ms for long ones.

Typing in the bar over 100,000 rows, on the main thread of a window without a screen (`measure_results`): median 5.4 ms and 95% 7.1 ms for a key and its frame. With the filter on, median 4.5 ms and 95% 6.3 ms. The slowest frame while the answer came had a median of 8.8 ms and a 95% of 11.0 ms, which also counts work that the app does on other threads. **The worst single key took 21.6 ms**, more than two frames at 120 Hz.

Checked:

- `scripts/check.sh` passes. The lab tests pass: 118 tests in five suites. The one about exact values now also searches for them on every MySQL version of the lab.
- Tests cover `NULL`, bytes, long values, letters beyond ASCII, sorted and limited results, rows that arrive later in groups of many sizes, copies from an old view, and many sorts, filters and searches at once.

Not as planned:

- Nothing of the task was left out.

What remains open:

- Not tested: the bar with VoiceOver, on a real screen, and a search in results near the memory cap. PostgreSQL was not searched in a lab test; the search does not know the database.
- Rows that arrive while a search or filter is on are searched on the thread that stores them, about 1,000 rows at a time. A single value of many megabytes holds that thread for the time of one search.
- A sort cannot be stopped halfway. If it is out of date, its result is thrown away.
- A new run forgets the search and the filter of the last result.

For later tasks:

- **M7, export:** take `view` along as `Command::ExportResult` does now, and report `hidden`. `Selection::all` means everything that is shown.
- **M7, pins:** the order, filter and search belong to the `StoredResult`, so a pin keeps them. The bar belongs to the `Page` in the window; move it along with the page.
- **M10, editing:** `Grid::cell` gives the row as the server sent it. Keep edits by that number and never by position. The bits of a search are worked out once, so an edited value needs a new search.
- `StoredResult::value` and `shown` take that number, too. `rows` and `FetchRows` take positions in the view of now.
