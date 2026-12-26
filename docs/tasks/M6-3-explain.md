# M6-3: Explain

- **Depends on:** M6-1
- **Owns:** New plan modules in `crates/db/`, the explain command in `crates/app/` and `crates/cli/`, and the plan view in `crates/ui/src/results/`.

## Goal

Show the plan of a statement as a tree, on both databases.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Explain; Shortcuts. TRD: EXP-1 to EXP-6; CTR-1 to CTR-3; Security review.

## Build

- First, in a commit of its own: `Command::Explain` and `Capabilities::explain`.
- Settle the **Check first** in EXP-2 against the lab's servers, and record the answer in the report.
- A neutral tree in `db`, read from the JSON of each server. Unknown parts stay as text.
- Explain and Explain and Run. The second is judged as the statement itself.
- The tree in the results area, with full scans and the most expensive step marked, and a switch to the server's text.
- Placeholders are filled as for Run (M6-2).

## Done when

- Explain never runs a write, shown for every statement kind on both databases.
- On a read-only profile, a plan is allowed only for reads.
- Plans of every lab version can be read, and a plan that cannot be read shows the server's text.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Advice about the query.

## Report

Built on 26 Dec 2026. Choices are in `DECISIONS.md` entries 161 to 168.

- `Language::explainable` says whether a statement has a plan, where it begins after an `EXPLAIN` of the user's, and whether its text names something that could run meanwhile. `policy::check_plan` is the gate for it.
- `Session::plan` runs our `EXPLAIN` so that the server cannot write. `Engine::explain` builds it, and `Engine::read_plan` reads the answer into `Plan` and `Step` (`crates/db/src/plan.rs`).
- The tree is `crates/ui/src/results/plan.rs`: Cmd+Option+Enter, "Explain and Run", and a switch to the server's text. The tool has `raptor-cli explain`, with `--run` and `--text`.

**Check first (EXP-2), seen on the lab's servers:**

- `EXPLAIN FORMAT=JSON` of 8.0 and 8.4 was the same for the 13 statements that were compared: `query_block`, with each part under its own name.
- 9.7 has `explain_json_format_version = 2` by default: `query_plan`, a tree of steps with `operation` and `inputs`. For an `UPDATE` or `DELETE` of one table it says only `<not executable by iterator executor>`. With version 1 it writes the older form.
- `EXPLAIN ANALYZE FORMAT=JSON` fails on 8.0 and 8.4 with error 1235, with their default settings, and works on 9.7. As text, `ANALYZE` works on all three, for queries.
- PostgreSQL has one form from 9.0 to 18, with more fields in newer ones.
- **A plain `EXPLAIN` can write.** On all three versions of MySQL, a subquery on a view whose function inserts a row did insert it, and `@z := 5` in a derived table did set the variable. PostgreSQL ran a function declared `IMMUTABLE` that calls one that writes. Checking the text is not enough, which is why there is `Session::plan`.

Checked:

- `scripts/check.sh` passes. The lab tests pass: 118 tests in five suites, 8 of them new. On each of the seven servers, 14 to 16 statements with a plan and up to 24 others are explained, and the tables, the rows and the log of the writing function are the same after each.
- The fuzz target `classifier` now also checks what Explain would send. 758,508 inputs in 61 seconds, without a find. The other targets were not run again.

Not as planned:

- The contracts are not in a commit of their own. They came with the code that answers them, first in `sql` and `db`, then in `app`.
- Explain refuses more than EXP-4 asks for: statements with functions that Raptor does not know, on every profile, and on MySQL a write that names a view.
- Explain and Run measures only queries on MySQL, because the server does nothing else.

What remains open:

- On MySQL, a function hidden in a view can still run while the server plans, if it does not write to a table: it can sleep, take a lock, set a variable or change a temporary table. PostgreSQL allows changes to temporary tables, too. Extensions that write outside the transaction cannot be stopped.
- Not tested: MySQL before 8.0.18, which has no `EXPLAIN ANALYZE`, plans of partitioned tables, plans with parallel workers, and very large plans. The tree was looked at in pictures of a window without a screen, and not with VoiceOver.
- With parallel workers, PostgreSQL's loops count each worker, so the most expensive step may be another one than by the clock.

For later tasks:

- **M9:** use `Command::Explain` with `measured: false` for `explain_query`, and never offer `measured` there. The gate knows the actor. The answer is `EventKind::Explained`, whose tree can be serialized. Its details and text hold names, conditions and values of the statement.
- **M6-4:** a plan is no `Page`. `ResultsPane::grid` is `None` while a plan is in front, and `ResultsPane::plan` has it.
- `serde_json` keeps the order of keys now, because `db` turns on `preserve_order`.
