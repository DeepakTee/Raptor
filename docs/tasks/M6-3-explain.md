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

Not started.
