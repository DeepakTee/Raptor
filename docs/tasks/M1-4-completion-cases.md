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

**Built (25 Dec 2026):** 368 cases in `crates/sql/tests/completion/cases/`: the PRD's 20, with their queries compared by script to the PRD's text, and 348 more. `README.md` there explains the format, `rules.txt` lists the rules, and `COVERAGE.md` maps each rule to its cases. A test fails if a rule has no case or the map is out of date.

**The runner** names the case, its file and line, its rules, the query, what was expected and what was found. Stub engines prove that each expectation can pass and fail. Every list is also checked for 200 entries at most, repeats, the versions it carries and a replaced range that holds the cursor.

**Pending:** all 368, through one `pending:` line at the top of each file. 85 of them already pass, only because the engine still offers nothing. The total is printed on every run.

**Untested:** no engine has met these cases, so a wrong expectation can still be hiding; M1-7 should report one, not bend it. The queries were not run on a MySQL server. Accepting and dismissing with keys belongs to M3-3.

**Ambiguous rules and the reading chosen.** The first three are `DECISIONS.md` entries 29 to 31.

| PRD | Reading |
| --- | --- |
| Ties are alphabetical, yet `id, name, email` comes first | Defined order for columns and enum values |
| Two sources have the same column name | Same label; `insert` and `detail` differ |
| "A keyword that expects a name" | `FROM`, `JOIN`, `UPDATE`, `INTO`; not `SELECT` or `ON` |
| "Best first" in the table against the ranking list | Match quality first, then the table's order, then closeness. So a linked table in another schema beats an unlinked one after `JOIN`, as the PRD's case wants |
| Tables, views, CTEs, schemas after `FROM` | Tables, views and CTEs are one group ordered by closeness, so this query's CTEs come first |
| "Aliases" in expressions | Aliases from the select list. No case says whether table aliases are offered |
| Which side of a join condition comes first | The column that holds the foreign key |
| Conditions after the third table | Only those that involve the table just joined |
| The all-columns entry when some are listed | Inserts the remaining ones |
| Cursor in the middle of a word | The text before it is matched, and the whole word is replaced |
| "A single match" for inline text | One prefix match in the same capitals that needs no quotes or schema in front |
| The original name of an aliased table | Offers nothing, since MySQL rejects it |
| `*` in `COUNT(*)` or a multiplication | Not expandable |
| Unknown schema, or no current schema | Not underlined: it may only be hidden |
| A temporary table created in the same file | Not underlined: the catalog never lists it |

**For other tasks:**

- M1-7: `CASE="part of a name" cargo test -p raptor-sql --test completion cases` runs those cases even while pending. Delete the `pending:` lines when done.
- `raptor-sql` now has `raptor-catalog`'s `test-support` feature as a dev-dependency.
- `recent` holds labels, so accepting `id` from one table also raises `id` from another.
