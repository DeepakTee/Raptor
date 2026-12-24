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

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
