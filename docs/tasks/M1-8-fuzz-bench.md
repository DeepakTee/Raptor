# M1-8: Fuzzing and benchmarks

- **Depends on:** M1-6, M1-7
- **Owns:** `crates/sql/fuzz/`, `crates/sql/benches/`, the related CI jobs, `docs/reports/M1-performance.md`. Fixes in `sql` are allowed.

## Goal

Prove the engine never crashes and stays fast, and keep it that way in CI.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: Performance budgets (PRF-1 to PRF-3); Testing, CI and release. PRD: Performance targets; Milestone 1.

## Build

- Fuzz targets for lexer, splitter, classifier and completion with random text and cursor. Fuzzing needs a nightly compiler, so document the setup without changing the project's stable version.
- `criterion` timings over the full case set on the large catalog, reporting 95th percentile and worst case.
- An instruction-count benchmark on Linux that fails CI at a 20% rise, with a documented way to accept a new baseline.
- A nightly 10-minute fuzz job. Turn every crash into a permanent test.
- Complete the CLI check left open by M1-6.

## Done when

- Ten minutes of fuzzing per target finds no panic or hang.
- Time targets are met, or misses are reported with a profile showing the cause.
- An artificial slowdown is shown to fail the instruction-count check.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

New completion features.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
