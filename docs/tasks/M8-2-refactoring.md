# M8-2: Refactoring

- **Depends on:** M8-1
- **Owns:** A new module in `crates/sql/src/query/`, and its use in `crates/ui/src/editor/` and the workspace.

## Goal

Rename, qualify and extract within one statement, or say why not.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Refactoring; Rules for every feature. TRD: REF-1 to REF-3; Changes to shared contracts, `Language`; CTR-1 to CTR-3. Also "For later tasks" in [M6-5](M6-5-go-to-definition.md), and `DECISIONS.md` entries 177 to 179 on what makes a name certain.

## Build

- First, in a commit of its own: `Language::refactor`, which returns edits or a reason for refusing, and the command for it.
- All uses of an alias or a CTE, the reverse of what `define` finds.
- **Rename** an alias or a CTE, with a field for the new name.
- **Qualify Columns:** the alias in front of every column of the statement.
- **Extract to CTE:** the selected subquery becomes a `WITH` clause, with a name that nothing else has.
- Each is one step to undo, by keyboard and in the palette.

## Done when

- It refuses if a new name collides in any scope that sees it, if any name in the statement is not resolved, for a correlated subquery, and on servers without CTEs. A sentence says which.
- Tests in both dialects cover nested scopes, shadowed names, `USING`, `ORDER BY` with an alias of the select list, quoted names, and names that differ only by case.
- On the lab, a refactored query returns the same rows as before.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Changes to more than one statement, and to anything on the server.

## Report

Not started.
