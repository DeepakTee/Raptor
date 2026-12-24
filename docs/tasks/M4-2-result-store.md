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

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
