# M1-4: Completion test cases

- **Depends on:** M1-1
- **Owns:** `crates/sql/tests/completion/`: case files and the test runner.

## Goal

An independent, readable specification of correct completion. Write expectations from the PRD, not from what the engine happens to do.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: all of Autocomplete. TRD: Completion engine (CMP-4).

## Build

- A plain-text format a non-programmer can extend: the query with `|` as cursor, the rule covered, and expectations such as first items in order, exact set, must include, must not include, inserted text and no popup.
- All of the PRD's required cases, copied exactly.
- At least 150 more, covering each row of "What it suggests", each scope rule, each ranking rule, inline text, quoting, and diagnostics that must stay silent.
- Cases for partly loaded schemas, versions with different reserved words, and case-sensitive table names.
- A runner that names the failing case and rule. Cases may be marked pending until M1-7, and the total pending is printed.

## Done when

- The format is explained in one short file, and a coverage list maps every PRD rule to case names.
- The runner is proven against a stub: one passing and one failing case.
- Ambiguous PRD rules are listed in the report, with the reading chosen.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Changing the engine to make cases pass.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
