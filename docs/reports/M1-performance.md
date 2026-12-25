# M1 performance and fuzzing

25 December 2026. MacBook Pro, M3 Pro, 36 GB, macOS 26.5.1, Rust 1.100.1, release build. This Mac is faster than the base M1 that the targets were first written for (`DECISIONS.md` entry 8).

**Verdict: every target is met, with room to spare.**

## Completion

The large catalog has 5,000 tables and 100,000 columns. The queries are all completion cases plus some chosen to be slow: 341 queries, 20 runs each.

| Where | Median | p95 | p99 | Worst | Target (p95 / worst) |
| --- | --- | --- | --- | --- | --- |
| Query alone | 0.05 ms | 1.23 ms | 1.45 ms | 4.0 ms | 10 / 50 ms |
| After 2,000 lines of SQL | 1.78 ms | 2.97 ms | 3.19 ms | 5.6 ms | 10 / 50 ms |

The slowest query is `SELECT customer_name_3`. Without a `FROM`, every column of the schema is searched. In a long file, most of the time goes into splitting the whole text (1.7 ms for 2,000 lines). Underlining errors in all 2,000 lines takes 5.2 ms.

Repeat with `cargo run --release -p raptor-sql --example measure_completion`, or `cargo bench -p raptor-sql` for `criterion`.

## Instruction counts

Times on GitHub's shared machines vary too much to compare. `scripts/instructions.sh` counts CPU instructions with `valgrind` on Linux instead, and fails if completion or splitting needs 20% more than the baseline in `crates/sql/benches/instructions.txt`.

- **It is stable:** a second run differed by 0.0%.
- **It catches a slowdown:** with `ARTIFICIAL_SLOWDOWN=1`, which does the work twice, it reported +100.0% for completion and +99.5% for splitting, and failed.
- **To accept a rise that is worth it:** run `scripts/instructions.sh --accept` and give the reason in the commit message.

The baseline holds for arm64 and Rust 1.100.1. Count again when the compiler changes. The CI job uses GitHub's `ubuntu-24.04-arm` machine. It has not run there yet, because the repository has no remote.

## Fuzzing

Ten minutes for each target, all on one day:

| Target | Runs | Result |
| --- | --- | --- |
| Lexer | 45.5 million | Clean |
| Splitter | 38.6 million | Clean, after correcting the check described below |
| Classifier | 16.7 million | Clean |
| Completion | 3.1 million | Clean |

Two finds came before these runs:

1. **A real bug: the lexer hung.** Inside an executable comment (`/*! ... */`), a custom delimiter stopped a name but was not read as a delimiter, so the lexer never moved on. The app would have frozen a background thread. Fixed, with permanent tests in `crates/sql/tests/fuzz_finds.rs`. The lexer now also always moves at least one character.
2. **A wrong check in the fuzz target.** It took a statement of one non-breaking space for empty. To MySQL that character is a name, so the splitter was right.

Run it with `scripts/fuzz.sh`, which also explains the setup. A nightly job does the same on GitHub.
