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

Built on 25 Dec 2026 in `crates/db/src/mysql/run.rs`.

- **Streaming:** rows go through a bounded channel in groups of 1,024 rows or 1 MB, and after 50 ms also if fewer have come. A reader that falls behind slows the server.
- **Limits:** one row more than the limit is asked for and hidden. A statement marked `own_limit` keeps all of its rows. If the server ignores the limit, the run stops here.
- **Stopping:** the user's cancel, the memory cap, the time limit and a reader that went away all use the same `KILL QUERY` on a connection of its own, through the same tunnel. The run ends only when no `KILL` is on its way and a ping has worked.
- **Slow cancels:** `cancel` fails with `ErrorKind::StillRunning` after 5 seconds. The run goes on, and may still end.

Tested on MySQL 8.0, 8.4 and 9.7: 21 tests, one of them through a tunnel. 1,000 cancel races for each version, in which 196 to 285 statements finished before the cancel; the next statement always worked.

Measured on the owner's M3 Pro against the lab, 200 runs each, with server and network included:

| | Median | 95% | Worst |
| --- | --- | --- | --- |
| `SELECT 1`, release build | 0.23 ms | 0.64 ms | 1.36 ms |
| 500 of 100,000 rows, release build | 0.41 ms | 0.50 ms | 1.50 ms |

So the added time is far below 20 ms. `SELECT SLEEP(60)` is cancelled in under 1 second. Cancelling a result that streams at full speed took 0.55 s in a release build, and 2.5 s without optimization, because what the network still holds must be read.

Not tested: a statement that takes more than 5 seconds to notice a cancel, since none does so reliably. A proxy between app and server, where the connection id could belong to another server.

For other tasks:

- `Statement::own_limit` is new, and `sql` must say when to set it (M4-3).
- `ResultPart::End` closes each result set and says why. It is missing after an error or a cancel.
- `Session::in_transaction` is right after every statement, failed or not.
- `DbError::position` is the byte offset of a syntax error.
