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

**Built (25 Dec 2026):** the service in `crates/app` (`core.rs` for what is shared, `connection.rs` for opening sessions and the background loader, `local.rs` for the commands, `question.rs` for what the user is asked, `policy.rs` for the gate), and `raptor-cli` with `--profile`, `--uri`, `--folder` and `profiles`.

**Checked against the lab:** the CLI gives the same suggestions as for the sample catalog on MySQL 8.0, 8.4 and 9.7 by URI, from a saved profile, and through SSH with a key, a locked key and a password. `JOIN` after `orders` offers `invoices` from `billing`. An SSH host that is not trusted is not written to `known_hosts`.

**Checked with the fake engine** (`crates/app/tests/connections.rs`, 15 tests): loading order, cache before the server answers, stale marks, refresh of one schema, DDL refresh, refresh on focus, idle close, questions, cancelling, deleting, a panic while loading, and logs. 40 runs in a row passed.

**For other tasks:**

- `Command::Connect` ends when the whole schema is loaded. `Connected` arrives as soon as the server has answered, and `CatalogChanged` with every part.
- A job may emit `Asked`. Send `Command::Answer` with its job id. It waits until then, or until it is cancelled.
- `LocalService::refresh_after_ddl` is the hook for M4-3. It reads names again, then the current schema and every schema that the statement names.
- `Core::open` opens a session for any use, and shares the tunnel. M4-3 opens tab sessions with it.
- `Suspend` closes tunnels before the Mac sleeps. The window must send it.
- `Disconnect` returns once the cache is on disk. Send it before the app quits.
- Changed settings of a connected profile count after it is disconnected. Only read-only counts at once, if it was turned on.

**Not built here:** closing idle *tab* sessions, because there are none before M4-3. The loader's own session closes after the profile's idle time.

**Not tested:** the CLI's hidden password prompt on a real terminal; tests answer through a pipe. The real Keychain was not touched.
