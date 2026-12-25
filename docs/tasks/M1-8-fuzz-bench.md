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

**Built (25 Dec 2026):** four fuzz targets with `scripts/fuzz.sh`, `criterion` benches, the instruction-count check with `scripts/instructions.sh`, a CI job for each, and a test that runs the real command-line tool on the PRD's cases (left from M1-6).

**Measured:** completion 1.23 ms at p95 and 4.0 ms at worst; after 2,000 lines 2.97 ms and 5.6 ms (targets 10 and 50 ms). Details, fuzz results and the slowdown proof: `docs/reports/M1-performance.md`.

**Found and fixed:** the lexer from M1-3 hung on a custom delimiter inside an executable comment.

**Not tested:** the GitHub jobs, because the repository has no remote yet. The scripts they call run here.

**For other tasks:** add a target to `scripts/fuzz.sh` when a new parser reads outside input, as M2-3 does.
