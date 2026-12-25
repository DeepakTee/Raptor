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

**Built (25 Dec 2026):** `mysql::uri::{parse, write}`, reached through `Engine::read_uri` and `Engine::write_uri`, so that `app` need not name MySQL. The result is a `ConnectionUri`. Fuzz target `uri` in `crates/db/fuzz`, run by `scripts/fuzz.sh`.

**Checked:** tables of cases for addresses, logins, TLS, other parameters and refusals; a property test that writing and reading again changes nothing; 15 malformed URIs with a planted password. Ten minutes of fuzzing, 21.2 million runs, is clean.

**For other tasks:** show `notices` as they are, and `ignored` as a list. A URI says nothing about its text in errors, because in a malformed one any part could be the password. `verifyServerCertificate` is understood too, since it changes what `useSSL` means.
