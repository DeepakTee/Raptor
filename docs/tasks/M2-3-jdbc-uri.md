# M2-3: JDBC URI

- **Depends on:** M1 gate
- **Owns:** The JDBC module in the MySQL part of `crates/db/`, and its fuzz target.

## Goal

Paste a JDBC URI, get a filled-in form, and never leak its password.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: JDBC URI. TRD: JDBC `sslMode` mapping.

## Build

- Parse `jdbc:mysql://` and `mysql://` with optional port and schema, IPv6 hosts and percent-encoding.
- Map the listed parameters, including `useSSL`, `requireSSL` and `serverTimezone`, and the TRD's `sslMode` table with its notices and warnings.
- Return the password separately as a secret. Return ignored parameters by name.
- Reject multi-host, `loadbalance`, `replication` and `mysql+srv` with a clear message.
- Write a URI from connection settings, always without a password.

## Done when

- Table-driven tests cover each rule and conflicting parameters; parse then write then parse gives the same settings.
- No error message or debug output contains the password, even for malformed input.
- Ten minutes of fuzzing finds no panic.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

The form itself (M3-5).

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
