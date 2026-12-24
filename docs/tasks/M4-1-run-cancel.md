# M4-1: Run, cancel and limits

- **Depends on:** M3 gate
- **Owns:** The run and cancel modules in the MySQL part of `crates/db/`, and their tests.

## Goal

Run any statement, stop it reliably, and leave the session healthy.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: findings 2, 7 and 8; Query execution (RUN-2 to RUN-7); CNC-4; CON-6, CON-8. PRD: Running.

## Build

- The session states idle, running, cancelling, draining, and lost.
- Streaming row batches through a bounded channel that slows reading when the receiver falls behind. Pass the server's bytes, and handle several result sets, warnings and affected counts.
- `sql_select_limit` changed only when needed, asking for one row more than the limit. An explicit `LIMIT` wins.
- Cancel for a named run over a separate connection, through the same tunnel. It does nothing if that run has ended. Accept no new statement until the cancel returns and a ping succeeds.
- At the byte cap, kill the query and then drain.
- Report a cancel that has not worked after 5 seconds so the user can close the connection.
- Error position in the statement when the server gives one.

## Done when

- Lab tests on all three versions cover every run, cancel and memory-cap case in the TRD's failure list, including 1,000 cancel races.
- Drops during a result, a transaction and a cancel never re-run anything.
- `SELECT SLEEP(60)` cancels within 1 second, and added time per query is measured against 20 ms.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Safety prompts and storage of results.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
