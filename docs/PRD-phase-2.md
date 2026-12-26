# PRD: Raptor, phase 2

> What comes after version 1. The [PRD](PRD.md) still describes version 1 and holds wherever this page is silent. How to build it is in the [technical requirements for phase 2](TRD-phase-2.md), and progress is in [next-steps.md](../next-steps.md).

Dec 26, 2026 · Approved by the owner, see "Decided by the owner"

## Summary

Phase 2 takes Raptor from a client for writing queries to one that also covers the work around them: understanding a plan, exploring results, changing data, seeing a schema, and letting AI clients read it.

It comes in nine milestones, M6 to M14. The first three improve daily query writing, which is still the core bet. The later ones widen the product and carry more risk, so each can be dropped without harming the ones before it.

The order of priorities stays: never lose the user's work or data, correct suggestions, speed, looks, extra features.

## Scope

| Milestone | Features | Size | Waits for |
| --- | --- | --- | --- |
| **M6: daily writing** | Query parameters, explain, find and filter in results, go to definition, favorites for one engine | Medium | Nothing |
| **M7: results** | More export formats, pinned results, following a foreign key | Medium | M6 |
| **M8: editor** | SQL formatter, refactoring | Medium | M7 |
| **M9: MCP** | AI clients read the schema and capped results, never write | Large | M8, a threat review |
| **M10: data** | Editing cells, charts | Large | M8 |
| **M11: schema** | ER diagrams, table designer | Large | M10 |
| **M12: servers** | MariaDB, cloud IAM login | Medium | M8 |
| **M13: AI** | Writing SQL and explaining errors with Claude, through the user's own Claude account | Medium | M9 |
| **M14: sync** | Favorites, themes, settings and connections in a folder of the user's | Medium | M8 |

Still not planned, and kept in [LATER.md](../LATER.md): databases beyond MySQL, MariaDB and PostgreSQL, MySQL before 8.0, Linux, Windows, Intel Macs, plugins, SSH one-time codes, URIs with several hosts, accounts and telemetry.

## Rules for every feature

- **Nothing runs by itself.** A feature that produces SQL shows it first, or runs only a read that the user just asked for.
- **The same gate.** Read-only profiles, questions before unsafe writes and the rule for unknown statements apply to every new way of running SQL.
- **Both databases.** A feature works on MySQL and PostgreSQL, or its section says why not.
- **Everything by keyboard**, listed in the command palette, with visible focus. No new toolbar.
- **The version 1 performance targets still hold** with every feature present.

## M6: daily writing

### Query parameters

A query can hold placeholders, and Raptor asks for their values before it runs. This makes favorites reusable.

- `:name` works in both databases. `?` works in MySQL and `$1` in PostgreSQL, where `?` is an operator.
- Running a statement with placeholders opens a small form with one field for each name. A name that occurs twice is asked once.
- Each value is text, a number or `NULL`. The form suggests which, from the column that the placeholder is compared with, and offers the values of an `ENUM`.
- The last values of a tab are filled in again. They are forgotten when the tab closes and are never written to a file of their own.
- Enter runs, Esc cancels. Nothing is sent until every value is valid.
- The text in the tab never changes. The history keeps the statement as it ran, so it can be repeated.
- Placeholders are not looked for in strings, comments or the bodies of routines and triggers.

### Explain

- **Explain** shows the server's plan for the current statement without running it. It appears as a tree in the results area, with rows, cost and the index used for each step.
- If a statement calls a function that Raptor does not know, a question explains what could happen, and the user decides. Where the function could change data, there is no plan.
- Full table scans and the most expensive step are marked. Raptor states facts and gives no advice.
- The server's own text is one switch away, and is all that is shown if the plan cannot be read.
- **Explain and Run** shows measured times. It really runs the statement, so it passes the same checks as Run, and its name says so.

### Find and filter in results

- Cmd+F in the results searches the loaded rows, with the number of matches and keys for next and previous.
- **Filter** hides rows without a match. **Filter by This Value** starts from the selected cell.
- When the result is limited, the count says that only loaded rows were searched.
- Copy and export take what is shown, and say so.

### Go to definition

- On a table, view, routine or column, it opens the details panel that the schema tree already has.
- On an alias, a CTE or a derived table, it moves the cursor to where the name is introduced.
- Works with a shortcut and Cmd+click. If the name is not known, one sentence says so.

### Favorites for one engine

- A favorite remembers the kind of database that it was written for, and its alias is offered only there.
- "All databases" is a choice. Favorites from version 1 keep that setting.
- The favorites list always shows all of them, with the kind of database.

### Done when

- Every rule above has a test, on both databases where a server is involved.
- A placeholder can never change the structure of a statement, shown by fuzzing.
- Explain never runs a write, shown for every statement kind.
- Filtering 100,000 loaded rows takes 200 ms or less and does not block typing.

## M7: results

### More export formats

Export to a file as CSV, TSV, JSON, Markdown or `INSERT`, with the choices that copying already has. The file is complete or absent, never half written.

### Pinned results

- **Pin** keeps a result when the next statement runs, so two runs can be compared by switching between them.
- A pinned result shows its statement and the time of its run.
- It counts toward the memory limit for all results. Nothing is freed without asking.
- Pins end with their tab and are not restored after a restart.

### Following a foreign key

- On a cell of a foreign-key column, **Go to Referenced Row** reads the row that it points to. **Show Referencing Rows** lists the tables that point to this row, and reads from the one chosen.
- The rows appear as a further result of the same tab, so uncommitted changes are visible. The current results stay.
- The query is shown with its result, and can be opened in a tab.
- It is offered only where the origin of the column is certain, and works for keys of several columns if all of them are in the result.

### Done when

- Every format gives the same bytes in a file as on the clipboard.
- Pinned results respect the limit of 1 GB, and following a key works on both databases, also inside an open transaction.

## M8: editor

### SQL formatter

- Formats the selection, the current statement or the whole file, as one step to undo.
- Only spaces, line breaks and the case of keywords may change. Comments stay where they belong.
- A statement that Raptor cannot read fully is left as it is, and a sentence says so.
- Three settings: indent width, keyword case, and commas at the end or start of a line. No more, so that there is one Raptor style.

### Refactoring

- **Rename** an alias or a CTE everywhere it is used in the statement.
- **Qualify Columns** adds the alias to every column of the statement.
- **Extract to CTE** turns the selected subquery into a `WITH` clause.
- Each changes only the current statement, is one step to undo, and does nothing when unsure.

### Done when

- Formatting twice gives the same text as once, and never changes the meaning, shown on all completion cases and by fuzzing.
- A refactored query returns the same rows as before on the test databases.

## M9: MCP

An AI client can read schemas and capped query results through Raptor, without ever receiving a password. The design, tools and safety rules are already written: "Future MCP support" in the [TRD](TRD.md). They hold unchanged.

- Off by default, and turned on for each profile.
- No tool can write. A proposed write opens in a tab for the user to run.
- Every call is visible as it happens and can be stopped.

A threat review comes first.

### Done when

- The threat review is written, and every danger in it has an answer and a test.
- An AI client can answer a question about the test database, and a list of hostile inputs, including instructions hidden in table comments, gets no write, no secret and no unapproved query.

## M10: data

### Editing cells

This is the feature that can do the most harm, so it is built around review.

- Editing changes nothing on the server at first. Changed cells, new rows and deleted rows are marked and can be undone one by one.
- **Review Changes** shows the exact statements. **Apply** runs them together: all succeed or none does.
- If somebody else has changed a row in the meantime, nothing is applied, and the row is shown.
- Possible only when each row is certain: one table, a primary key or a unique key without `NULL`, and all its columns in the result. Otherwise a sentence says what is missing.
- Never on read-only profiles.
- In a tab with an open transaction, the changes join it and the user commits as usual.
- `NULL` and an empty text are different choices. Closing a tab with unapplied changes asks first.

### Charts

- A result can be shown as a line, bar or scatter chart. Raptor suggests columns, and the user can change them.
- It draws the loaded rows only, and says so when the result is limited.
- Copy as an image. No dashboards, no saved charts.

### Done when

- Tests cover a row changed by somebody else, a lost connection while applying, an open transaction, and values at the limits of each type, on both databases.
- No sequence of edits in a randomized test changes a row that was not marked.
- A chart of 100,000 rows scrolls and resizes within the frame target.

## M11: schema

### ER diagrams

- Shows a table with its neighbors by foreign key, and grows from there. A whole schema can be shown up to 200 tables.
- Read only. A click opens the table's details. Moved tables keep their place while the diagram is open.
- Copy as an image.

### Table designer

- A form for columns, keys and indexes, to create a table or change one.
- Its result is SQL in a new tab. The designer never runs anything.
- When a change can lose data, such as a dropped column or a shorter type, the SQL has a comment that says so.
- It offers what the connected server supports, and refuses a table with parts that it cannot represent rather than dropping them.

### Done when

- A diagram of 200 tables appears within 1 second.
- For every table in the test databases, creating it again from the designer gives the same structure.

## M12: servers

| Feature | What the user gets | Limits |
| --- | --- | --- |
| **MariaDB**, supported long-term releases | Everything version 1 does on MySQL | Its own words and functions in completion |
| **Cloud IAM login** | A command that prints a short-lived password, such as that of a cloud provider's tool | Raptor holds no cloud login. It asks before a command runs for the first time or after it changed |

### Done when

- The connection failure suite and the completion cases pass on MariaDB.
- IAM login is tested with a command that returns an expiring password. The real cloud services are the owner's to try.

## M13: AI

- **Write SQL** turns a question into a query, and **Explain Error** says what may be wrong. The answer opens in a tab and never runs by itself.
- Off by default. It uses Claude, and the user pays Anthropic directly. Raptor never pays for or resells it.
- **With a Claude account:** Raptor uses the Claude Code that is installed on the Mac, with the plan that the user is signed in with there. If nobody is signed in, **Sign In to Claude** starts Claude Code's own login in the browser. If Claude Code is missing, Raptor says so and links to its installation page.
- **With an API key** from the Claude Console, for people without Claude Code. The key is stored in the Keychain.
- Raptor has no Claude login screen of its own, because Anthropic does not allow that in other companies' apps. It never sees the user's Claude password or login token.
- Turned on for each profile. The app shows what is sent: the question, the SQL, and names and types from the schema. Never rows, passwords, hosts or user names.
- Autocomplete stays as it is: rules on this Mac, without a network.

### Done when

- A test plants marker values in rows, hosts and secrets, and finds none in any request.
- With the feature off, the app makes no such connection and does not start Claude Code.
- Signed in, signed out, missing, too old, over its usage limit: each state of Claude Code has a sentence and an action.

## M14: sync

- The user can choose a folder for favorites, themes, settings and connections, for example one that a cloud drive keeps in step. There is no account and no server of ours.
- Passwords, history, scratch files and schema caches never go there.
- If two Macs changed the same thing, both versions are kept and the user chooses.

### Done when

- Changing the same favorite on two Macs loses neither version.

## Shortcuts

Proposed, and none is taken by version 1:

| Action | Shortcut |
| --- | --- |
| Explain | Cmd+Option+Enter |
| Find in results | Cmd+F, when the results have the focus |
| Go to definition | F12 or Cmd+click |
| Pin result | Cmd+Option+P |
| Format | Cmd+Option+L |

## Decided by the owner

On 26 December 2026 (`DECISIONS.md` entries 145 to 150):

- [x] **When to start?** Now, with all milestones, in the order above. There is no trial period that anything waits for.
- [x] **MySQL 5.7?** No. MySQL 8.0 and later is enough.
- [x] **Which AI provider?** Claude, used with the user's own Claude account.
- [x] **Plugins, Linux and Windows?** No.
