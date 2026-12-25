# M4-2: Result store and export

- **Depends on:** M3 gate
- **Owns:** The results module of `crates/app/`.

## Goal

Hold large results compactly and never alter a value.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: Result storage (RES-1 to RES-5); API-4, API-5; CNC-4. PRD: Results.

## Build

- Column blocks of 1,024 rows holding server bytes, with a separate null flag. Format only when a value is shown, copied or exported.
- Results addressed by handle, readable while rows still arrive.
- Byte counting per result, including overhead, and 1 GB across all results. Reaching the total asks the user and frees nothing alone.
- Exact display of `BIGINT`, `DECIMAL`, dates, text, JSON and binary as hex with size.
- Background sorting by row order, correct for numbers, dates and nulls, without moving data.
- Copy as tab-separated text, CSV or `INSERT`, and CSV export. Null is an empty field and an empty string is `""`. State when the result is limited. `INSERT` quoting comes from `sql`.

## Done when

- Round-trip tests cover extreme numbers, zero dates, every null and empty case, quotes, line breaks, invalid UTF-8 and binary.
- 100,000 rows can be sorted and exported without blocking readers; time and memory are reported.
- Build and test with generated batches, without a database.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Drawing the grid.

## Report

Built on 25 Dec 2026 in `crates/app/src/results/`, with small additions in `db` (`RowBatch`), `sql` (`Language::quote_text`, `quote_bytes`) and `store` (`export`).

- **Storage:** blocks of 1,024 rows or 1 MB. Each value costs 4 bytes besides its own, and the highest bit of them marks `NULL`. Small groups from slow statements are joined.
- **Reading:** a reader holds a lock only while it copies one value. Sorting and export work on a list of shared blocks.
- **Memory:** `Results::is_full` says when all results together reach the limit. It frees nothing.
- **Formats:** tab-separated, CSV and `INSERT`, for any selection, in the order shown. A file replaces an older one only when it is complete.

Measured on the owner's M3 Pro in a release build with 100,000 rows of 8 columns, one run:

| | |
| --- | --- |
| Memory | 14.4 MB, and 0.4 MB for an order |
| Sort by whole number, decimal, text, date | 25, 24, 40, 27 ms |
| CSV export | 47 ms |
| Slowest read of 50 rows meanwhile | 0.10 ms of 106 reads |

17 tests, all without a database.

Not tested: a real export to a network drive, a full disk, and results near 1 GB.

For other tasks:

- `StoredResult` is public and is read directly (`shown`, `value`, `rows`), because one event for each screen would be slow. `FetchRows` stays for other front ends.
- The writer returns only how many rows it wrote. Whoever asks for an export must say when the result was limited (`StoredResult::is_complete`).
- The service does not use any of it yet (M4-3).
