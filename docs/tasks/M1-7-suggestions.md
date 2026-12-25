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

**Built (25 Dec 2026):** `mysql/complete/` collects, ranks and writes suggestions and the inline text; `mysql/diagnose.rs` finds unknown names.

**Cases:** all 368 pass and none is pending. No case was changed. Three queries give the same output 1,000 times, each time from a new catalog and engine.

**First timing** on an M3 Pro, release build (`cargo run --release -p raptor-sql --example measure_completion`), 341 queries on the large catalog plus `shop`, 20 runs each:

| Document | Median | p95 (target 10 ms) | Worst (target 50 ms) |
| --- | --- | --- | --- |
| The query alone | 0.05 ms | 1.2 ms | 3.5 ms |
| After 2,000 lines | 1.6 ms | 2.8 ms | 5.2 ms |

**Choices** are in `DECISIONS.md` entries 35 to 38.

**Limits:**

- Diagnostics skip a statement with any part the parser did not understand, stored programs, and every table that the document itself creates or alters.
- An unknown qualifier, as in `zz.id`, is not underlined: it may be a schema.
- Table aliases are not offered as suggestions, only used in what others insert.
- Keywords are inserted in capitals whatever the user types.
- Nothing was compared with a running server. That needs M2-1.

**For other tasks:** `CompletionItem` gained `cursor`: where the cursor goes inside the inserted text, for calls and snippets. When a `*` is expanded, `replace` covers the `*` and its qualifier.
