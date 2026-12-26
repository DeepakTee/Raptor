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

Built on 27 Dec 2026. Choices are in `DECISIONS.md` entries 194 to 199.

- `crates/app/src/keys.rs` finds the keys and writes the query. It uses the origins of M7-1, the catalog's keys in both directions and the values of the stored result.
- `Command::FollowKey` runs like any statement: in the tab's session, through the gate, with a row limit, and into the history.
- In the window: "Go to Referenced Row" and "Show Referencing Rows…" in the palette, the menu bar and the menu of a cell. A list asks if several keys fit.

Checked on MySQL 8.0, 8.4 and 9.7 and PostgreSQL 9.0, 9.6, 14 and 18 (`crates/app/tests/connection_failures/keys.rs`):

- Keys of one and of two columns, from either of its columns, a key into another schema, and two keys on one table. Both ways.
- Names with spaces and capital letters, and a text with quotes, a backslash and what looks like placeholders.
- Decimals with 40 digits, times with microseconds, bytes, `BIT`, `ENUM` and unsigned numbers on MySQL, and `timestamptz`, `bytea`, `uuid`, `char` and `boolean` on PostgreSQL.
- `NULL`, also in half of a key, a missing column, an expression, a view, a renamed column of a derived table, a join of a table with itself, and a temporary table that hides the target. Each gives a reason, and no statement is sent.
- Rows that only the open transaction sees. On PostgreSQL also a query that fails: the transaction goes on with its changes.
- Schemas that were not loaded are read first.

Checked with a server in memory: one statement for one click, a choice before anything is read, a busy tab, a tab that has moved to another connection, a changed profile, a lost session, and a read-only profile. In the window: the results stay, the query is shown and opens in a tab, and the keyboard moves on.

Not as planned:

- The menu of a cell always has both entries, and the reason comes after the click. Finding out before would send a question to the server for every menu.

What remains open:

- "Show Referencing Rows" needs the structure of every schema. While a large server is still loading, the first use waits for that. It can be cancelled.
- A key that was created or dropped elsewhere counts from the next refresh.
- Following a key was not looked at on a real screen, nor with VoiceOver.

For later tasks:

- **M10:** `Session::origins`, `Language::row_source` and `keys::same_place` are what editing needs to know a row for certain. `literal` in `keys.rs` writes a value so that it is equal, or refuses.
