# M1-5: Parser and scope

- **Depends on:** M1-2, M1-3
- **Owns:** The parser and scope modules of `crates/sql/`.

## Goal

Know what the cursor can see and what fits there, even in unfinished SQL.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: Completion engine steps 3 to 5 (CMP-2, CMP-3); CNC-3. PRD: Working out scope; Required test cases.

## Build

- A hand-written parser with recovery: on an unexpected token, record a gap and resume at the next clause keyword. Do not use `sqlparser` or similar.
- Read the whole statement, including text after the cursor.
- Resolve aliases, joins, CTEs (including recursive), derived tables, `UNION`, correlated subqueries, `LATERAL`, and multi-table `UPDATE` and `DELETE`.
- Work out output columns of CTEs and derived tables, including `SELECT *`.
- Report the cursor context: table, column, qualified column, `ON` condition, insert list, enum value and so on.
- Limit nesting to 128 levels and statements to 1 MB, without unbounded recursion. Check cancellation between stages.

## Done when

- Tests cover each construct both complete and cut off at every token.
- 10,000 nested parentheses do not overflow the stack or hang.
- Scope can be printed in a readable form for debugging.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Choosing or ranking suggestions (M1-7).

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
