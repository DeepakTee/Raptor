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

Built on 26 Dec 2026. Choices are in `DECISIONS.md` entries 186 to 188.

- `ColumnMeta::origin` holds what the server sends: names from MySQL, numbers from PostgreSQL. `ColumnMeta::table` stays as it was, for copying as `INSERT`.
- `Session::origins` turns that into names that are certain now, and only when somebody asks. `CatalogSnapshot::column` finds the column for them.
- `Language::row_source` checks a server's word against the text of the statement. **The protocol alone is not enough**, as the table shows.

**Check first**, on MySQL 8.0, 8.4 and 9.7, which answer alike, and on PostgreSQL 9.0, 9.6, 14 and 18, which do too:

| Column of | MySQL sends | PostgreSQL sends |
| --- | --- | --- |
| A table, with or without an alias | Schema, table and column, and the alias of the table | Numbers of the table and column |
| A view, merged or not | The view and its column | The view and its column |
| A derived table or a CTE, merged or not | The real table, but **the column's name inside the derived table** | The real table and column |
| `(SELECT customer_id AS id FROM orders) x` | `orders.id`, which is wrong | `orders.customer_id` |
| An expression, a union, `WITH ROLLUP`, a recursive CTE | Nothing | Nothing (`ROLLUP` was not tried) |
| A partition or a child table | Not tried | The table that the query names |
| A temporary table that hides a table | The same as for the hidden table | Another number, in the schema `pg_temp_…` |
| A table joined with itself | The alias tells the two apart | Nothing tells them apart |

So on MySQL a name counts only if the statement confirms that its alias stands for that table itself, and if `SHOW CREATE TABLE` does not say that the table is temporary.

Checked:

- `crates/db/tests/lab/origins.rs` has all of this on every version, and PostgreSQL columns that were renamed or dropped after the query. `crates/sql/src/query/rows.rs` has the rules for the text.
- `origins` is the only thing that sends a query for this, and nothing calls it for a result by itself.
- `scripts/check.sh` and the lab tests of `raptor-db` pass.

What remains open:

- On MySQL, a column that comes through a CTE or a derived table counts as unknown, even if its name is right.
- On MySQL, a temporary table that was dropped after the query is not noticed.

For later tasks:

- **M7-3 and M10:** ask `origins` in the session that has read the result, then `row_source` with the statement that was sent. `Several` is enough for a key of one column. A key of several columns, and every edit, needs `One`.
