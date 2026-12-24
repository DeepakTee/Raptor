# M2-7: Connection service

- **Depends on:** M2-2, M2-3, M2-4, M2-5, M2-6
- **Owns:** `crates/app/`, `crates/cli/`.

## Goal

Join storage, connections and catalog into one service, and prove it from the command line.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Connections and credentials; Cache and refresh; Milestone 2. TRD: System architecture; CNC-1; Connections, TLS and SSH (session paragraph); CAT-7, CAT-8; SEC-3; MCP-2.

## Build

- Commands to list, save, test and delete profiles, import a JDBC URI, connect, disconnect, refresh and describe.
- On connect: load the cache at once, refresh in the background on a separate session, and swap in each stage as it lands. Mark the catalog stale if a refresh fails.
- Refresh one object, a schema or everything; refresh on focus at most every 5 minutes; and provide the hook for refresh after DDL.
- Events that ask the user to approve a host key or enter a missing secret. Never answer on the user's behalf.
- Idle sessions close after 30 minutes unless a transaction is open or temporary tables may exist.
- Extend the policy gate with profile and read-only state, using capabilities rather than engine names.
- CLI commands to connect by profile or URI and complete against the live catalog. Take passwords from a prompt, not an argument.
- A small fake engine for tests only.

## Done when

- The CLI suggests correctly for the lab's `shop` schema, directly and through SSH.
- `JOIN` after `orders` offers `billing.invoices` on a live connection, once background loading finishes.
- The fake engine connects, introspects and returns rows without changes to `app` or `catalog`.
- Stale, cached and DDL-refresh behavior is tested. For DDL, trigger the hook from a test.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Any window.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
