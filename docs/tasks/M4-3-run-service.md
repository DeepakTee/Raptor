# M4-3: Run service and safety

- **Depends on:** M4-1, M4-2
- **Owns:** The run and policy modules of `crates/app/`, related `crates/cli/` commands.

## Goal

Connect the editor to the database through one gate that prevents accidents.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Running; Sessions; Connections (read-only). TRD: RUN-1, RUN-7; SEC-3; API-2; CON-9; ARC-3.

## Build

- Commands for run current, selection and all, cancel, load all rows and pick limit. Run all stops at the first error.
- One session per tab, opened on first run, with `USE`, transactions and temporary tables kept apart.
- The gate: refuse everything SEC-3 lists on read-only profiles, and ask before `UPDATE` or `DELETE` with neither `WHERE` nor `LIMIT`. Tie each approval to the exact statement.
- "Load all rows" says that the query runs again before it does.
- Track open transactions, including those opened by `SET autocommit=0`, for the status bar and closing a tab.
- After a lost connection, reconnect on the next run and say what was lost. Never re-run.
- Refresh affected objects after successful DDL, using the M2-7 hook. Follow `USE` for the tab's current schema.
- A CLI command to run a statement through the same gate.

## Done when

- Lab tests cover separate transactions in two tabs, reconnect messages and DDL refresh.
- An adversarial list of writes disguised as reads is refused on a read-only profile.
- Exactly 500 rows is not marked as limited; 501 is, and shows 500.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Drawing.

## Report

Built on 25 Dec 2026 in `crates/app/src/run.rs` and `policy.rs`, with `raptor-cli run`.

- **One command:** `Run` takes the document and says which part to run: at the cursor, a selection or everything. Limits come with the request, so "no limit" and "load all rows" are the same command with other limits.
- **Sessions:** one per tab, opened on first run through the profile's shared tunnel. An idle one closes after the profile's idle time, unless a transaction is open or it may hold variables, temporary tables or locks.
- **The gate:** decisions 91 and 92. It refuses the whole run or lets all of it through.
- **After a statement:** the default schema and `sql_mode` are read again if they may have changed. DDL refreshes the schema, if the profile is loading one.
- **Events:** `StatementStarted`, `StatementFinished`, `ResultStarted`, `RowsStored`, `ResultEnded`, `SessionChanged`, `Reconnected`, `NotStopped`, `Copied`, `Exported`.

Tested with 16 tests against a server in memory, 7 against real servers and 1 of the real CLI binary. The lab tests cover separate transactions in two tabs, `autocommit = 0`, killed sessions, DDL refresh, 500 and 501 rows, and cancelling directly and through SSH. A read-only profile refused 24 writes, most of them disguised as reads, on 8.0, 8.4 and 9.7, and the table stayed as it was.

Not tested: 1 GB of real results, a question that waits longer than `net_write_timeout`, and sleep during a run.

For other tasks:

- **"Load all rows" must say that the query runs again before it sends the command** (M4-4). The service cannot know whether the user was told.
- Closing a tab, changing its connection, disconnecting and quitting end a session. The front end asks first if `TabSession::in_transaction` is set. Then it sends `CloseSession`.
- `LocalService::result` gives direct access to a result for drawing. `refresh_after_ddl` is gone, since the service does this itself.
- `SampleServer` can answer statements (`SampleState::answers`), for window tests.
- `db` has new session methods, `context` and `use_schema`, and `Statement::row_limit` replaces `own_limit`.
