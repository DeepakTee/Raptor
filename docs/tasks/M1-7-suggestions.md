# M1-7: Suggestions and ranking

- **Depends on:** M1-4, M1-5
- **Owns:** The completion, ranking, inline text and diagnostics modules of `crates/sql/`.

## Goal

The core of the product: the right suggestion, first, every time.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: all of Autocomplete. TRD: Completion engine step 6 (CMP-1, CMP-7); CAT-4.

## Build

- Candidates for every row of the PRD's "What it suggests" table, including foreign-key `JOIN` tables, full `ON` conditions, enum values and `*` expansion.
- Ranking in the PRD's exact order, ending alphabetically so output is stable. At most 200 items.
- Correct inserted text: backticks where needed, and an alias when a column name is ambiguous.
- Inline text only when one continuation is clear.
- Unknown-name diagnostics only when that schema's structure is fully loaded. When unsure, report nothing.
- Built-in functions and statement snippets. Write descriptions ourselves rather than copying the MySQL manual.

## Done when

- Every case from M1-4 passes with none pending. Do not weaken a case; if one looks wrong, report it.
- The same input gives the same output across 1,000 runs.
- A first timing on the large catalog is reported against 10 ms and 50 ms.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Name-based join guesses (`DECISIONS.md` entry 10), and AI.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
