# M6-2: Parameters

- **Depends on:** M6-1
- **Owns:** The placeholder modules of `crates/sql/`, the run and policy modules of `crates/app/`, the value form in `crates/ui/`, and `crates/cli/src/run.rs`.

## Goal

Run a statement with placeholders, with values that can never change its structure.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Query parameters. TRD: Changes to shared contracts; PAR-1 to PAR-9; CTR-1 to CTR-3; Security review.

## Build

- First, in a commit of its own: `Command::Run.values`, `Refusal::NeedsValues`, `Language::placeholders` and `Language::fill`.
- Placeholders found by the lexer of each dialect, and filled as literals.
- The gate judges the filled text. The history keeps it. Error positions are mapped back to the tab.
- The form: one field for each name, text, number or `NULL`, a suggested type from the compared column, and the values of an `ENUM`.
- The last values stay in the memory of the tab.
- Values as arguments of the command-line tool, in a way that does not suggest passing secrets.

## Done when

- A new fuzz target shows that filled text has the same tokens, with one literal for each placeholder and an optional sign.
- Tests cover casts, `:=`, slices, JSON operators, strings, comments and routine bodies in both dialects.
- A read-only profile and the question about a missing `WHERE` work on filled statements.
- Lab tests run statements with values on both databases.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Prepared statements. Raw SQL as a value.

## Report

Not started.
