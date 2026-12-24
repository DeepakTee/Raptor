# M5-2: Performance and architecture proof

- **Depends on:** M4 gate
- **Owns:** `scripts/measure/`, `docs/reports/M5-performance.md`, `crates/app/tests/headless/`. Fixes anywhere, coordinated with M5-1 for `ui`.

## Goal

Measure every promise on the right machine, and prove the core needs no window.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: Performance budgets; ARC-2; MCP-1 to MCP-6; Milestone 5 row of the Delivery plan. PRD: Performance targets.

## Build

- A repeatable script for each row of the TRD's budget table, run on a release build with the large catalog and a 2,000-line file.
- Measure on the owner's M3 Pro (`DECISIONS.md` entry 8). List any result with little margin as a risk on slower Macs.
- Profile and fix misses, worst first.
- A test-only front end that connects, runs a query and reads rows through `app` with no window.
- Check that no MCP crate, setting or menu item ships.
- An optional side-by-side with DataGrip for launch, completion and scroll, run by the owner, because the PRD claims to feel faster but sets no baseline.

## Done when

- The report lists target, result, machine and method for every row, including misses.
- The headless test passes in CI with a fake engine and in the lab with MySQL.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Changing a target to make it pass.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
