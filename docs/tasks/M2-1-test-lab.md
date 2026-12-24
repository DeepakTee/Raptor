# M2-1: Database test lab

- **Depends on:** M1 gate
- **Owns:** `testlab/`, `scripts/db-tests.sh`, `docs/testing.md`.

## Goal

One command that gives any agent realistic, disposable MySQL and SSH servers.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: Testing, CI and release (all, including TST-1 to TST-4); finding 10. PRD: Rules; Required test cases.

## Build

- Containers for MySQL 8.0, 8.4 and 9.7, pinned by digest, bound only to `127.0.0.1` on random ports.
- Variants: no TLS, TLS signed by a test authority, a certificate for the wrong host, `lower_case_table_names=1`, and a low-privilege user.
- An SSH server that reaches a database not exposed to the host, with key and password login and a replaceable host key. Add a jump host.
- The `shop` and `billing` schemas, a large generated schema, and a wide-value table for later result tests.
- A way to drop connections on demand and capture traffic between SSH server and database.
- Generate all keys and certificates at run time; commit none.

## Done when

- `scripts/db-tests.sh` starts the lab, runs tests behind a `db-tests` feature, and always cleans up only what it started.
- It fails, not skips, when Docker is unavailable.
- `docs/testing.md` explains the private-copy runner and separate macOS account. Setting those up is left to the owner.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Product code, and registering any runner.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
