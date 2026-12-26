# M7-1: Column origins

- **Depends on:** M6 gate
- **Owns:** `crates/db/src/result.rs` and the parts of `crates/db/src/mysql/` and `crates/db/src/postgres/` that describe result columns. In `crates/app/`, the lookup of an origin in the catalog.

## Goal

Know for certain which column of which table a result column shows, or know that it is none.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Following a foreign key. TRD: ORG-1 and ORG-2; Changes to shared contracts, `ColumnMeta`; CTR-1 to CTR-3. For later use of the same data, EDT-1 to EDT-3.

## Build

- First, in a commit of its own: the origin in `ColumnMeta`, with schema, table and column name. Copying as `INSERT` uses the table that is there today, so keep that working.
- MySQL: take the names from the protocol.
- PostgreSQL: keep the numbers of table and column that the protocol sends, and look the names up only when somebody asks.
- In `app`: from a result column to the table and column of the catalog, or nothing.

**Check first**, on every server of the lab, and record it in the report:

- What the servers send for a column of a view, of a derived table, of a CTE and of a union, with and without an alias. MySQL can merge a view or a derived table into the query.
- What they send for a partition or a child table in PostgreSQL, and for a temporary table that hides a table.

## Done when

- Tests on every MySQL and PostgreSQL version of the lab cover plain columns, aliases, joins of a table with itself, expressions, unions, views, derived tables and temporary tables.
- An expression or a union has no origin. A view has none, or names the view.
- A result that nobody asks about costs no further query.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Following a key (M7-3), and whether a result can be edited (M10).

## Report

Not started.
