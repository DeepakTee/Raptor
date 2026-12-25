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

**Built (25 Dec 2026):** A parser that accepts any text (`mysql/parser/`) and the scope at the cursor (`mysql/scope/`). The token at the cursor counts as a name wherever one could stand, and the parser notes what fits there. `MySql::describe_scope` prints the result.

**Tests:**

- 33 constructs, each whole and cut off at every token. `tests/data/scope.txt` holds the result for each cut and was read line by line. Whole constructs leave no token unexplained.
- With the cursor between any two tokens of a whole construct, no table goes missing while it is in an expression.
- 4,000 random texts and cursors per run: no panic, same answer twice.
- 10,000 and 100,000 nested parentheses return at once as "too large". 128 levels fit in a 512 KB stack, the size of a macOS background thread: under 192 KB in a release build and under 384 KB in a debug build.
- By hand, the scope at the cursor of the M1-4 cases was compared with what they expect. They cannot pass before M1-7.

Nothing was compared with a running server. That needs M2-1.

**Measured** on an M3 Pro, release build (`cargo run --release -p raptor-sql --example measure_sql`). Lexing, splitting, parsing, resolving and printing together, small catalog:

| Document | Cursor in a short statement, p95 | All one `UNION`, p95 |
| --- | --- | --- |
| One statement | 0.05 ms | 0.03 ms |
| 10 KB | 0.12 ms | 0.25 ms |
| 1 MB | 11.1 ms | 24.8 ms |

In a 1 MB document nearly all the time goes to lexing all of it on each request. That alone is past the 10 ms target for completion, so M1-8 should decide whether large documents need caching.

**Limits:**

- The columns of `JSON_TABLE` are not worked out. The source counts as unknown, so nothing false is reported.
- After an unfinished backtick, the rest of the text is read as if the quote were closed. If another backtick follows later, the name runs up to it, as it does for the server.
- Results past 4,096 columns, more than 100 `USING` or `NATURAL` joins, and a fixed amount of work per statement end as "incomplete", never as an error.

**For M1-7:**

- Start with `parser::at_cursor`, then `scope::analyze`. `Position` says what fits, `levels` and `sources` what is visible, `star`, `common_columns`, `select_aliases` and `visible_ctes` give the rest. `Column::origin` leads to the table's column for types, enum values and keys, also through CTEs and derived tables.
- `Position::Unknown` means that only a word the parser expects can follow, or that it does not know. Offer keywords at most.
- `Output::complete` is false if there may be more columns. `Relation::Missing` means the loaded schema has no such table, but it may still be a temporary one created earlier in the document. `Relation::Unknown` cannot be told.
- For diagnostics, `Tree::names` lists every column in an expression with what it can see. Select aliases still have to be allowed for.
- `split.rs` (M1-3) gained `split_tokens`, so a document is cut into tokens only once.
