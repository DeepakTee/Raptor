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

**Built (25 Dec 2026):** `testlab/`: seven MySQL servers and three SSH servers in Docker Compose, pinned by digest, driven by `testlab/lab.sh`. `scripts/db-tests.sh` starts them, runs the tests behind `db-tests` and removes only a lab that it started. `docs/testing.md` explains it.

**Measured** on an M3 Pro: the lab is ready in about 9 seconds once the images are there. `load-large` adds 5,000 tables with 100,000 columns in 19 seconds. All servers together take about 5 GB.

**Checked by hand:** key login, the jump host, `hidden` reached only over SSH, cutting connections, swapping the host key, and a capture that shows the traffic of `notls`. Three tests check the servers' versions and TLS. Without Docker the script fails.

**For other tasks:**

- Include `testlab/lab.rs` for ports, keys and `lab::run`. Tests in one crate live in `tests/lab/`.
- Servers keep their data in memory, so `stop` and `start` give a fresh server, on another port. Read the port again.
- Tests share the servers. Create a schema of your own to change something.
- The Compose project is always `raptor-testlab`, so only one lab runs at a time.

**Left to the owner:** the private copy, the runner and its macOS account.
