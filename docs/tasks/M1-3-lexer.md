# M1-3: Lexer, splitter and classifier

- **Depends on:** M1-1
- **Owns:** The lexer, split, classify and quoting modules of `crates/sql/`.

## Goal

Turn any text, however broken, into tokens, statements and a safe statement kind.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: Completion engine steps 1 and 2 (CMP-2, CMP-5, CMP-7); API-2; SEC-3; MCP-8; CON-8. PRD: Working out scope.

## Build

- A lossless MySQL lexer: every byte belongs to a token, including unfinished strings, comments and backticks. Handle executable comments (`/*! */`), `ANSI_QUOTES`, `NO_BACKSLASH_ESCAPES` and non-ASCII names.
- A splitter that respects strings, comments and `DELIMITER`, which is never sent to the server. A broken statement must not affect the next.
- `classify` for every MySQL 8.0 to 9.7 statement type. Include writes hidden behind `WITH`, `EXPLAIN ANALYZE`, executable comments, `INTO OUTFILE`, locking reads and multiple statements. If unsure, return `Unknown`.
- A check for `UPDATE` or `DELETE` without `WHERE` and `LIMIT`, and one for attempts to change the transaction mode.
- Reserved words by server version, and name quoting.

## Done when

- Joining all tokens reproduces the input for random text, and no input panics.
- A table-driven test covers each statement type in the MySQL manual; the source version is noted.
- No write is classified as a read in the adversarial test list.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Parsing clauses and scope (M1-5).

## Report

**Built (25 Dec 2026):** `MySql`, an implementation of `Language`, with the lexer, splitter, classifier, reserved words and name quoting. `complete` and `diagnose` return nothing until M1-7 and M1-5.

**Tests:**

- 3,000 random texts per run, half of them built from quotes, comment marks and delimiters: tokens rejoin to the input, and nothing panics.
- `tests/data/mysql_statements.txt` has a line for each statement type in chapter 15 (13 in 8.0) of the MySQL 8.0, 8.4 and 9.7 manuals, read on 25 December 2026. Each runs plain and with comments around it.
- The disguised writes in `tests/mysql_classify.rs` are refused on 8.0, 8.4 and 9.7, under four SQL mode combinations.

None of this was compared with a running server. That needs the test database from M2-1.

**Measured** on an M3 Pro, release build (`cargo run --release -p raptor-sql --example measure_sql`):

| Text | Tokens, p95 | Split, p95 | Inspect, p95 |
| --- | --- | --- | --- |
| One statement | 8.4 us | 8.5 us | 2.0 us |
| 10 KB | 0.30 ms | 0.14 ms | 0.11 ms |
| 1 MB | 11.6 ms | 9.8 ms | 12.8 ms |

Inspect was measured on one `INSERT` of that size; its "one statement" is a very short one.

**Limits:**

- A stored procedure pasted without `DELIMITER` is cut at each `;`, as in the `mysql` client. "Run current" inside such a body would run one inner statement (relevant to M4-3).
- A missing quote affects the statements after it (`DECISIONS.md` entry 27).
- A view can call a stored function that writes. That is not visible in the text, so such a `SELECT` counts as a read.

**For other tasks:**

- Build a new `MySql` after the session runs `SET sql_mode`; otherwise a string may seem to end in the wrong place (M4-3).
- Words right after a `.` are always `Word`, never reserved. A `;` inside an executable comment is `Punctuation`.
- Text after the last `StatementSpan` holds no statement. Decide there whether the cursor belongs to the previous one.
- The limits in CMP-2 are not applied here: the classifier does not recurse and handles any size. M1-5 needs them.
