# M7-3: Follow a key

- **Depends on:** M7-1, M7-2
- **Owns:** A new module in `crates/app/src/` that builds the statement, and its use in `crates/ui/src/results/` and the workspace.

## Goal

Go from a cell to the row that it points to, and from a row to those that point to it.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Following a foreign key; Rules for every feature. TRD: NAV-1 to NAV-3, ORG-2; CTR-1 to CTR-3; Security review. In the first TRD: RUN-1 to RUN-7 and API-2.

## Build

- First, in a commit of its own: the command that follows a key from a cell of a stored result, and the answer that says which keys there are.
- The `SELECT`, from the foreign keys of the catalog and the origins of M7-1, with quoted names and literals and a row limit. It passes the gate.
- **Go to Referenced Row** and **Show Referencing Rows**, by keyboard, in the palette and in the menu of a cell. With several tables that point here, a list to choose from.
- The rows as a further result of the same tab. The results that are there stay, and the query is shown with its result and can be opened in a tab.
- If the structure of the other schema is not loaded, load it first and say so.

## Done when

- Tests on MySQL and PostgreSQL cover keys of one and of several columns, a key into another schema, names and values that need quotes, `NULL`, and rows that only the open transaction can see.
- It is not offered without a certain origin, without all columns of the key, for `NULL`, and while the tab is busy. A sentence says why.
- A statement is sent only after the user has asked for it, and never twice.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Relations without a foreign key, and following a key from the schema tree.

## Report

Not started.
