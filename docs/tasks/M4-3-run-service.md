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

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
