# M2-8: Connection failure suite

- **Depends on:** M2-7
- **Owns:** `crates/app/tests/connection_failures/`, `docs/reports/M2-connection.md`. Small fixes in `db`, `store` and `app` are allowed.

## Goal

Attack the connection layer as an independent reviewer. Give this to an agent that did not build M2-4, M2-5 or M2-7.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: finding 1; Connections, TLS and SSH; Security and privacy; Testing (failure cases). PRD: Connections and credentials.

## Build

- Tests for each connection case in the TRD's list: no TLS, wrong host name, and a clear-text password search in captured traffic, each through a tunnel; few privileges; lower-case names. The run, cancel and memory cases belong to M4.
- Connection drops during login and during introspection, and an SSH server that disappears.
- Changed host key at first connect and at reconnect.
- Plant marker values as password, passphrase, host, user and SQL, then search every log, config, cache and crash file. A host or user is allowed only in the profile file; secrets are allowed nowhere.
- Check that every failure names the right stage and gives a usable message.

## Done when

- All cases pass on 8.0, 8.4 and 9.7. Each security test is shown to fail when its protection is removed.
- Idle memory with the large catalog and cached load time are measured.
- The M2 gate is filled in.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

New features.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
