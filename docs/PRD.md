# PRD: Raptor, a native SQL client in Rust

> Written for MySQL alone. PostgreSQL was added on 25 December 2026 (`DECISIONS.md` entries 120 to 132). The scope below includes it. Where a section names only MySQL, PostgreSQL behaves alike unless a decision says otherwise. For the current state, see the [overview](README.md).

Dec 24, 2026 · @Deepak

## Summary

Build a native macOS SQL client for MySQL and PostgreSQL, written in Rust, whose autocomplete is good enough to replace DataGrip for daily query writing. It should also feel faster than DataGrip in every interaction.

The first user is a software engineer who writes MySQL queries at work every day. Free clients fall short for them mainly on table, column and join suggestions.

Six decisions are fixed:

- **Rust throughout.** Speed is a selling point, so no Electron, webview or JavaScript runtime.
- **macOS on Apple silicon only.** Support the lowest macOS version the libraries allow, expected to be 15. Do not spend time on Windows, Linux or Intel Macs.
- **MySQL 8.0 and later, and PostgreSQL 9.0 and later.** At first this was MySQL only. Build no further engine in version 1, and keep the code of each engine behind the interfaces in Built to extend.
- **Every tab is a `.sql` file** that the user can Save As.
- **Autocomplete everywhere**, driven by introspection of the connected server.
- **Public source, not open source.** Noncommercial use is free, use for work is paid, and distribution is not allowed (`DECISIONS.md` entry 143). The repository will be public, so keep company names, hosts, schemas and data out of it.

When requirements conflict, choose in this order: never lose the user’s work or data, correct suggestions, speed, looks, extra features.

## Scope

Version 1 covers connecting, browsing the schema, writing SQL and reading results.

| Area | In version 1 | Not in version 1 |
| --- | --- | --- |
| Server | MySQL 8.0 and later, PostgreSQL 9.0 and later | MariaDB, MySQL 5.7, other databases |
| Connection | Connection form, optional JDBC URI, TLS, SSH tunnel, saved profiles | Cloud IAM login, SSH one-time codes, multi-host JDBC URIs |
| Schema | Tables, views, columns, keys, indexes, routines, triggers | Visual table designer, ER diagrams |
| Editor | Tabs, highlighting, autocomplete, find and replace | SQL formatter, refactoring, AI features |
| Results | Virtualized grid, copy in several formats, sort of loaded rows, export in the same formats, pinned results, following foreign keys, query history, favorite queries | Editing cells, charts |
| App | Light and dark themes, well-known themes, a choice of font, user theme files, session restore | Windows, Linux, Intel Macs, plugins, sync, accounts, telemetry |

Do not build anything in the right-hand column, even if it looks quick. Record the idea in the repository’s `LATER.md` instead.

## Architecture and stack

Use one Cargo workspace with six crates, and keep all slow work off the main thread.

*Diagram: The window never waits on SQL parsing, disk or network (crates and what each one owns)*

ui · Window, tabs, editor, schema tree and results grid, built with gpui-kit · Main thread only: draws and handles input\
commands\
events\
app · Tab and session state; starts background work; drops answers that arrive too late\
sql · Lexer, statement split, · scope, completion · No UI, no network\
catalog · Schema snapshot and · name indexes · Read without locks\
db · Sessions, queries, · cancel, introspection · mysql\_async, Tokio\
store · .sql files, profiles, · cache, passwords · Safe file writes\
MySQL server\
Disk and OS keychain

| Need | Choice | Why |
| --- | --- | --- |
| UI | [`gpui-kit`](https://github.com/longbridge/gpui-kit) 1.1 (Apache-2.0) | GPU-drawn native UI with a code editor, completion hook and virtualized table |
| MySQL driver | [`mysql_async`](https://github.com/blackbeam/mysql_async) 0.37 (MIT or Apache-2.0) | Asynchronous, pure Rust, supports TLS |
| SSH | [`russh`](https://github.com/warp-tech/russh) 0.67 (Apache-2.0) | Pure Rust, so nothing extra to bundle |
| Completion parsing | Own code in `sql` | Must handle unfinished SQL |
| Highlighting | The `sql` lexer, or the kit’s SQL grammar | Prefer one source of truth if the editor allows it |
| Passwords | `keyring`, latest stable release | Stores secrets in the macOS Keychain |

Pin exact versions and commit `Cargo.lock`. Versions were current on 24 December 2026.

### Rules

- `sql` depends only on `catalog`. Neither may depend on UI, Tokio or the MySQL driver.
- The catalog is an immutable snapshot swapped in whole, so completion never waits for introspection.
- Tag every completion request with the document version. Cancel it, or drop its result, once the text has changed.
- No blocking calls and no `unwrap` on input, network or file results in the `ui` crate.
- Run `cargo fmt`, `clippy` with warnings as errors, and all tests except the database ones in CI on Apple silicon macOS.
- Test `db` against real MySQL 8.0, 8.4 and 9.7 containers on the owner’s own Mac, because GitHub’s hosted Macs cannot run containers. Never connect that Mac to the public repository as a runner.

### Built to extend

The owner plans to add databases, connection types, themes and schema details later. Each should be an addition in one place, not a change across the app.

| To add later | Extension point | In version 1 |
| --- | --- | --- |
| Another database | `Engine` interface in `db`: connect, run, cancel, introspect, list capabilities | MySQL and PostgreSQL |
| Another query language | `Language` interface in `sql`: split statements, highlight, complete, quote names | MySQL and PostgreSQL dialects, which share one parser |
| Another way to connect | `Transport` interface in `db`: opens a route to the server, whatever the engine | Direct and SSH |
| More schema details | Independent introspection steps that each add to the catalog | The steps listed under Introspection |
| Editor and app themes | Theme files with named colors, read at startup | Light, dark, sixteen well-known themes, and any file in the user’s themes folder |

- **Capabilities, not names.** The UI asks what an engine supports, such as schemas, foreign keys or transactions. `ui` and `app` never check for an engine by name.
- **Each engine stays in its modules.** Driver types, error codes and catalog queries never appear in `ui`, `app` or `catalog`.
- **Catalog objects** have shared core fields, such as name, kind, parent and columns, plus a map of extra details. The UI can show an extra detail it does not know about.
- **Results are not always rows.** The result type allows for a document result later, but version 1 builds only the table.
- **Saved files carry a version number.** Profiles also record their engine and transport. Old files are upgraded, and unknown fields are kept.
- **No colors in code.** Every color comes from the theme.
- **Stop there.** Add no plugin system, dynamic loading or other interface without a use in version 1.

A NoSQL database can reuse connections, tabs and themes, but needs its own query language, completion and result view.

Keep a short `EXTENDING.md` with the steps for adding an engine, transport, introspection step and theme.

### Future MCP support

After version 1, AI clients should be able to use this app through MCP (Model Context Protocol). Version 1 ships no MCP code, but must leave room for it.

- **Service first.** `app` has no UI dependency. The window and the command-line tool both send it commands, and MCP later becomes a third sender in its own crate.
- **One gate.** Every command says who sent it, and one check in `app` decides whether it may run.
- **Read only.** An AI client can read schema and capped query results. It can propose a write, which opens in a tab for the user to run.
- **Off by default**, turned on per profile, and passwords are never shared.

The [technical requirements](https://claude.ai/artifact/FHgsD38G1Amdtur2sPSurT) hold the full design.

### Learning from Zed

Study [Zed](https://github.com/zed-industries/zed) for ideas, but do not copy its editor code. Zed is a fast native editor in Rust, and its UI framework, GPUI, is the one under `gpui-kit`.

| Zed crate | License | Use here |
| --- | --- | --- |
| `gpui`, `sum_tree` | Apache-2.0 | May be used as dependencies |
| `editor`, `text`, `rope`, `language` | GPL-3.0-or-later | No copying, porting or depending on them |

Using the GPL crates would require releasing this app under the GPL and would rule out a closed commercial version later. Ideas worth following: text stored as a tree of chunks, edits separated from how lines are displayed, parsing in the background, and stale results dropped.

Run `cargo deny` in CI to reject dependencies whose license is not on an approved list.

### Main risk

The editor component is the least proven part of this stack. Milestone 0 tests it before anything is built on it. If it fails, stop and report; do not switch frameworks without the owner’s approval. The other crates stay usable either way.

## Connections and credentials

A user can save several connection profiles and assign one to each tab.

- **Profile fields:** name, host, port (3306), user, password, default schema, TLS mode, CA file, color label, read-only switch.
- **TLS modes:** required with verification, required without verification, off. Default to verification for remote hosts and off for localhost. Never downgrade silently.
- **Test connection** shows the server version, or the server’s own error text.
- **Passwords** go in the operating system’s credential store through the `keyring` crate. If no store is available, ask for the password each session and keep it in memory only.
- **Profile file:** everything except the password, stored as TOML in the app’s config folder.
- **Never write** passwords, query text or result values to logs or crash output.
- **Read-only profiles** run `SET SESSION TRANSACTION READ ONLY` on every session, and the app refuses writes, statements it cannot classify, and attempts to make the session writable again. This prevents accidents; a restricted MySQL user is the real protection, and the form should say so.

### Connection form

The form is the main way to add a connection, and a basic one needs only the first screen.

- **Always visible:** name, host, port (filled in as 3306), user, password, default schema (optional), Test connection and Save.
- **SSH tunnel:** a switch that reveals the SSH fields when turned on.
- **Advanced, collapsed:** TLS mode, CA file, color label, read-only switch, JDBC URI.
- Mark problems next to the field that caused them, and keep everything typed when a test fails.

### JDBC URI

A JDBC URI is an optional shortcut. Pasting one fills in the form, and the form can show the matching URI to copy.

```text
jdbc:mysql://db.example.com:3306/shop?user=app&sslMode=VERIFY_IDENTITY
```

- Accept `jdbc:mysql://` and plain `mysql://`, with an optional port and schema, IPv6 hosts and percent-encoded values.
- Map `user`, `password`, `sslMode`, the older `useSSL` and `requireSSL`, `connectTimeout` and `connectionTimeZone` (also spelled `serverTimezone`).
- Move a password found in the URI straight to the Keychain. Remove it from the visible field and from any copied URI.
- Treat `sslMode=PREFERRED` as required TLS, because it would otherwise fall back to an unencrypted connection. If TLS fails, explain why and let the user decide.
- List parameters that are ignored. Do not fail on them, and do not hide them.
- Reject multi-host, `loadbalance`, `replication` and `mysql+srv` URIs with a clear message.

### SSH tunnel

Any profile can connect through an SSH server, because the first user needs this for daily work.

- **Fields:** SSH host, port (22), user, and one of private key file, SSH agent or password. The database host is resolved from the SSH server’s side.
- **SSH config:** offer hosts from `~/.ssh/config` and honor `HostName`, `User`, `Port`, `IdentityFile` and a single `ProxyJump`.
- **Secrets:** key passphrases and SSH passwords go in the Keychain. Never copy or upload the key file.
- **Host keys:** check `~/.ssh/known_hosts`. Show the fingerprint and ask on first use. If a known key has changed, refuse to connect and explain.
- **Local end:** use one random TCP port per profile, open until its last session closes. Do not use a Unix socket, because the MySQL driver skips TLS on one without an error. Other programs on this Mac can reach the port but still need a database login. Bind it only to `127.0.0.1`.
- **TLS through the tunnel** must still verify the real database host name, not `localhost`.
- **Sharing:** one tunnel serves every session of a profile, including the one used for `KILL QUERY`. Send keepalives, and close it with the last session.
- **Errors** say which step failed: reaching the SSH server, SSH login, reaching the database, or MySQL login.

### Sessions

- Each tab gets its own MySQL session, opened on first run. `USE`, temporary tables and transactions in one tab never affect another.
- Introspection uses a separate session, so it never waits behind a user’s query.
- After a dropped connection, reconnect on the next run and say so. Never re-run a statement automatically, because it may already have taken effect.
- If a tab has an open transaction, show it in the status bar and ask before closing the tab.

## Introspection

The app reads the server’s schema into an in-memory catalog in the background, and the editor stays usable throughout. DataGrip loads metadata in [three levels](https://www.jetbrains.com/help/idea/introspection-levels.html.md) chosen by schema size; this product uses the same idea, with columns loaded earlier because completion needs them.

| Stage | What loads | When |
| --- | --- | --- |
| 1. Names | Schemas, tables, views, routines | On connect, all visible schemas |
| 2. Structure | Columns, types, comments, primary and foreign keys, indexes, routine parameters | Straight after stage 1 for the tab’s current schema; for another schema, when it is first expanded or referenced |
| 3. Source | View, routine and trigger definitions | Only when the user opens that object |

### Rules

- Read from `information_schema`: `SCHEMATA`, `TABLES`, `COLUMNS`, `STATISTICS`, `KEY_COLUMN_USAGE`, `REFERENTIAL_CONSTRAINTS`, `ROUTINES`, `PARAMETERS`, `TRIGGERS`. Use `SHOW CREATE` for stage 3.
- Fetch per schema in bulk. Never send one query per table.
- Publish each stage as soon as it lands. An open completion popup updates in place without moving the selected item.
- Ship built-in metadata for `information_schema`, `mysql`, `performance_schema` and `sys`; do not introspect them by default.
- Show only what the user’s privileges reveal. A missing privilege reduces the catalog and never blocks the connection.

### Cache and refresh

- Save the catalog to disk per profile. On reconnect, load it at once, then refresh in the background and swap in the new version.
- After a successful `CREATE`, `ALTER`, `DROP`, `RENAME` or `TRUNCATE` run from the app, refresh the affected objects automatically.
- Offer manual refresh for one object, one schema or everything. Refresh the current schema when the window regains focus, at most once every 5 minutes.
- Detect changes by refetching a schema in bulk and comparing it with the catalog. Do not rely on `TABLES.CREATE_TIME` alone.
- Show the last refresh time. If a refresh fails, keep the old catalog and mark it stale.

## Tabs and .sql files

Every tab is backed by a real UTF-8 `.sql` file from the moment it opens, so a crash never loses a query.

|  | Scratch tab | Saved tab |
| --- | --- | --- |
| Created by | New tab | Open, drag and drop, or Save As |
| File location | App data folder, `query-1.sql` and so on | Wherever the user chose |
| Writing to disk | Automatic, 500 ms after typing stops and at least every second during continuous typing | Only on Save; a dot marks unsaved changes |
| Save | Opens Save As | Writes the file |
| Closing | Moves the file to a recoverable closed-tabs list for 30 days | Asks if there are unsaved changes |

- **Save As** writes the new file, points the tab at it and renames the tab. A scratch file is removed only after the new file is safely written.
- **Safe writes:** write to a temporary file in the same folder, then rename it over the original. Follow symbolic links first, and keep the file’s permissions.
- **Unsaved changes in saved tabs** are backed up to the app data folder on the same schedule, for crash recovery.
- **Changed outside the app:** reload silently if the tab is clean; otherwise ask whether to keep this version or load the one on disk.
- **Same file twice:** focus the tab that already has it open.
- **Session restore:** reopen tabs, their order, cursor positions, connections and schemas. Do not restore results or run anything.
- **Tab connection:** store it in app state, never as extra text inside the user’s `.sql` file.
- **Tab actions:** reorder by dragging, close, close others, reopen closed, switch by keyboard.

## Autocomplete

This is the core of the product: suggestions must be right while the SQL is still incomplete. Build and test it as a library with no UI or network dependency.

### When it appears

- Automatically after an identifier character, `.`, a backtick, or a space following a keyword that expects a name, such as `FROM` or `JOIN`.
- On Ctrl+Space or Option+Esc anywhere. Never inside comments or string literals.
- Tab or Enter accepts, Esc dismisses. Enter inserts a newline when the popup opened by itself and the typed word already matches exactly.

### What it suggests

| Cursor position | Suggestions, best first |
| --- | --- |
| Select list, `WHERE`, `HAVING`, `ORDER BY`, `GROUP BY` | Columns in scope, aliases, functions, keywords |
| After `alias.` or `table.` | Only that source’s columns |
| After `schema.` | Tables, views and routines in that schema |
| After `FROM`, `UPDATE`, `INTO` | Tables, views, CTEs where valid, schemas |
| After `JOIN` | Tables linked by a foreign key to those in scope, then other tables |
| After `ON` | Full foreign-key conditions, then columns in scope |
| `INSERT INTO t (` | Columns of `t` not yet listed, plus an all-columns entry |
| After `SET` in `UPDATE` | Columns of the target tables |
| `USING (` | Columns common to both sides |
| Select list `*` | Action to expand into a column list |
| After an `ENUM` column and `=` or `IN (` | The allowed values |
| Statement start | Statement keywords, favorite queries by their alias, and snippets |

Each entry shows an icon, the name, and its type or owning table. Key columns are marked. Column comments appear in a side panel for the selected entry.

### Working out scope

- Use a hand-written, error-tolerant lexer and parser. Do not depend on a strict parser such as `sqlparser`, because it rejects unfinished statements.
- Read the whole statement, including text after the cursor, so a select list can use a later `FROM`.
- Resolve aliases, joins, CTEs (including recursive ones), derived tables, `UNION`, correlated subqueries and `LATERAL`.
- CTEs and derived tables expose their output columns, including those from `SELECT *`.
- Select aliases are offered in `GROUP BY`, `HAVING` and `ORDER BY`, not in `WHERE`.
- Split statements correctly around strings, comments and `DELIMITER`. A broken statement must not affect the next one.
- With no `FROM` yet, offer columns from the current schema, each labelled with its table. Accepting one inserts only the column name.
- Follow MySQL quoting: add backticks for reserved words and unusual names. Respect the server’s `lower_case_table_names` and `sql_mode`.
- Qualify a column with its alias when its name exists in more than one source in scope.

### Ranking

1. Fits the grammar at the cursor.
2. Match quality: exact, prefix, word start (`cid` finds `customer_id`), then fuzzy.
3. Closeness: this query’s scope, current schema, then other schemas.
4. Foreign-key relationship to sources in scope.
5. How recently the user accepted it, stored locally per profile.
6. Alphabetical, so the order is always the same for the same input.

Matching ignores case. Show at most 200 entries and never auto-accept.

### Autosuggestions

Show gray inline text only when there is one clear continuation: a foreign-key `ON` condition, or the rest of a name with a single match. Tab accepts it. If the popup is open, the popup takes Tab and the inline text is hidden. This is rule-based and makes no network calls.

### Errors in the editor

Underline unknown tables and columns only when that schema’s structure has fully loaded. When unsure, show nothing: a false error is worse than a missed one.

### Go to definition

F12 or Cmd+click on a name goes to what it means:

- A table, view or routine opens the details panel of the schema tree. A column opens that of its table, with the column's type, default and comment.
- An alias, a CTE or a derived table moves the cursor to where the query introduces it. So does a column that a CTE or a derived table names.
- If the name is not known, or if two things fit, one sentence says that this is not certain. Raptor never guesses.

### Required test cases

Test schema `shop`: `customers(id, name, email)`, `orders(id, customer_id, status, total, created_at)`, `order_items(id, order_id, product_id, qty)`, `products(id, sku, name)`, and a table named `group(id, name)`. Schema `billing`: `invoices(id, order_id, amount)`. Foreign keys follow the `_id` columns; `status` is `ENUM('new','paid','sent')`. The cursor is `|`.

```sql
SELECT | FROM customers                           -- id, name, email first
SELECT c.| FROM customers c                       -- exactly id, name, email
SELECT c.na| FROM customers c JOIN orders o ON 1  -- name; nothing from orders
SELECT * FROM cu|                                 -- customers first
SELECT * FROM gr|                                 -- inserts `group` with backticks
SELECT * FROM billing.|                           -- invoices only
SELECT * FROM orders o JOIN |                     -- customers, order_items, invoices before products
SELECT * FROM orders o JOIN customers c ON |      -- o.customer_id = c.id first
SELECT * FROM orders WHERE status = |             -- 'new', 'paid', 'sent' first
INSERT INTO customers (id, |)                     -- name, email; not id
UPDATE orders SET st|                             -- status
DELETE FROM orders WHERE cr|                      -- created_at
WITH t AS (SELECT id AS cid FROM customers) SELECT t.| FROM t        -- cid only
SELECT x.| FROM (SELECT total, status FROM orders) x                 -- total, status only
SELECT * FROM customers c WHERE EXISTS (SELECT 1 FROM orders o WHERE o.customer_id = c.|)   -- id, name, email
SELECT total AS amt FROM orders ORDER BY am|      -- amt first
SELECT total AS amt FROM orders WHERE am|         -- amt not offered
SELECT id FROM customers UNION SELECT | FROM orders   -- orders columns, not customers
SELECT 'c.| ' FROM customers c                    -- no popup
SELEC * FORM x; SELECT c.| FROM customers c       -- id, name, email despite the broken first statement
```

Add at least 150 further cases in this format, covering every rule above. Also fuzz the lexer and completion function with random text and cursor positions: they must never panic or hang.

## Running queries and reading results

The user can run the statement at the cursor, the selection or the whole file, and can always cancel.

### Running

- **Run current** executes the statement containing the cursor and briefly highlights it, so the user sees what ran.
- **Run all** goes in order and stops at the first error.
- **Cancel** sends `KILL QUERY` for that session’s connection id over a separate connection. The tab’s session stays open, but takes no new statement until the cancel has finished.
- **Writes without a `WHERE`:** ask before running an `UPDATE` or `DELETE` that has neither `WHERE` nor `LIMIT`.
- **Placeholders:** `:name` in both databases, `?` in MySQL and `$1` in PostgreSQL. Running a statement that has some opens a form with a field for each name. Each value is text, a number or `NULL`; the form suggests which from the compared column, and offers the values of an `ENUM`. Nothing is sent until every value is valid. The last values of a tab are filled in again until it closes, and are in no file of their own. The text in the tab stays, and the history keeps the statement as it ran.
- **Explain** shows the server's plan of the current statement, or of a selected one, and does not run it. It is a tree with the table, the index, the estimated rows and the cost of each step, and the server's other facts about the selected step. Full scans and the most expensive step are marked. The server's own text is one switch away, and is all there is if the plan makes no sense to Raptor. An `EXPLAIN` in front of the statement makes no difference. If the statement calls a function that Raptor does not know, a question explains that the server may run it while it plans: it cannot change tables then, but it could wait, take a lock or have other effects. The user chooses, and Cancel is the default. If the server could change data while it plans, Raptor refuses and says why. A read-only connection explains only reads.
- **Explain and Run** really runs the statement, and adds the real rows, times and loops. It passes the same checks as Run, and is in the query history. MySQL can do this only for queries.
- **Row limit:** 500 rows by default. Ask for one extra row to learn whether more exist, and hide it. Apply the limit with the session variable `sql_select_limit` rather than by editing the SQL. An explicit `LIMIT` in the query wins. Reset the variable when the user picks No limit.
- **Load all rows** runs the query again without the limit, in the schema that it ran in, and says so before running.
- **Memory cap:** at 256 MB per result, cancel the query on the server, clear what is left, and show that the result is incomplete.

### Results

- One result tab per result set, with the rows, time taken and server warnings. Statements without rows show the affected count.
- Rows appear as they arrive; the grid does not wait for the full result.
- Show `NULL` distinctly from an empty string. Show `BIGINT` and `DECIMAL` exactly, dates as the server sent them, and binary data as hex with its size.
- Truncate long cells in the grid and show the full value in a side viewer, with JSON indented.
- Select cells, rows or ranges. Copy them or the whole result as CSV, TSV, JSON, a Markdown table or `INSERT` statements. CSV and TSV with or without column names.
- **Export As…** writes all shown rows to a file in any of these formats. The file is complete or absent, and an older one stays until then.
- **Pin** keeps a result when the tab runs something else, with its order and filter. It says when it was run and what its statement is, which can be opened in a new tab. Pins count toward the memory limit of all results, and the question about that limit names them. They end with their tab, or when the user closes them.
- **Query history:** list the statements that were run, latest first, with connection, outcome, duration and age. For the selected one, also the time until the first result, the time to read the rows and their size. Search by text. Choosing one opens it in a new tab and never runs it. The user can clear the list.
- **Favorite queries:** keep the selection or the current statement under a name and an alias of one word. Typing the alias where a statement begins offers the query by its name, with its text beside it, and accepting inserts all of it. A list finds favorites by name, alias or text and opens one in a new tab. Nothing runs by itself. Favorites can be changed and deleted. Each is for one kind of database or for all, and its alias is offered only there.
- Clicking a header sorts the loaded rows only. Label it that way when the result is limited.
- **Find:** Cmd+F in the results searches the loaded rows as one types, without regard to case and in the whole of each value. It shows how many values match, marks them, and goes to the next with Enter and to the one before with Shift+Enter. When the result is limited, the count says that these are the matches in the loaded rows.
- **Filter** hides the rows without a match, and **Filter by This Value** those with another value than the selected cell. Sorting and a filter work together, and rows that arrive later pass both. Copying and exporting take the rows that are shown, and say how many the filter hides. Closing the search shows every row again.
- **Foreign keys:** **Go to Referenced Row** reads the row that the selected value points to, and **Show Referencing Rows** those that point to its row. If several keys fit, a list asks which one. The rows are a further result of the same tab, read in its session, with the query above them. The other results stay. Where the origin of a column is not certain, a value is `NULL` or a part of the key is missing, a sentence says why there is nothing to follow.
- Errors show MySQL’s code and message, and underline the position in the editor when the server gives one.

## User interface

The look is minimal and modern: the query and its results take the space, and controls appear when needed.

*Diagram: One window: schema, editor and results, with nothing else on screen (main window wireframe: layout, not final styling)*

local-dev · Filter tables · shop · customers · orders · id · customer\_id · total · products\
top-orders.sql · query-2.sql · +\
SELECT c.name, o.total · FROM orders o · JOIN customers c ON\
o.customer\_id = c.id · foreign key · o.customer\_id · bigint · c.id · bigint\
name · total · Example A · 120.00 · Example B · 75.50 · Example C · NULL\
Connected to shop · 3 rows, limit 500

### Visual rules

- No menu ribbon and no icon toolbar. Actions live in the command palette, shortcuts and right-click menus. Run and Cancel share one visible button.
- One accent color, used for the active tab, selection and focus. Everything else is neutral.
- Separate areas with spacing and thin lines, not boxes inside boxes, shadows or gradients.
- System font for the interface and a bundled open-license monospace font for SQL and results. Default sizes 13 and 14 px, adjustable.
- 4 px spacing grid, 28 px table and tree rows, 6 px corners.
- Follow the system’s light or dark theme, with a manual override. Text contrast at least 4.5:1.
- No animation longer than 120 ms, and none on typing, completion or scrolling.
- A profile’s color label tints the status bar, so production is easy to recognize.

### States to design

First launch, connecting, connection failed, schema loading, stale schema, query running, no rows, limited result, query error, connection lost. Messages are one plain sentence plus an action.

### Shortcuts

Follow macOS conventions, including the standard menu bar. macOS may reserve Ctrl+Space for switching keyboards, so Option+Esc also opens completion.

| Action | Shortcut |
| --- | --- |
| Run current statement or selection | Cmd+Enter |
| Run whole file | Cmd+Shift+Enter |
| Explain | Cmd+Option+Enter |
| Cancel query | Cmd+. |
| Show completion | Ctrl+Space or Option+Esc |
| New tab / close tab / reopen closed | Cmd+T / Cmd+W / Cmd+Shift+T |
| Save / Save As / open | Cmd+S / Cmd+Shift+S / Cmd+O |
| Go to table | Cmd+P |
| Go to definition | F12 or Cmd+click |
| Query history | Cmd+Y |
| Add to favorites / list favorites | Cmd+D / Cmd+Shift+D |
| Copy in a format to choose | Cmd+Shift+C |
| Choose connection / schema | Cmd+K / Cmd+Shift+K |
| Refresh schema | Cmd+R |
| Go to schema / editor / results | Cmd+1 / Cmd+2 / Cmd+3 |
| Command palette | Cmd+Shift+P |
| Find, in the query or in the results / toggle comment | Cmd+F / Cmd+/ |
| Next / previous match in the results | Cmd+G / Cmd+Shift+G |
| Pin a result, or unpin it | Cmd+Option+P |
| Show or hide schema tree | Cmd+B |

Every action must be reachable by keyboard, with visible focus.

## Performance targets

Speed is a requirement with a test, not a hope. These are design targets for a release build on the owner’s M3 Pro MacBook with 36 GB of memory, for now; they have not been measured yet.

| Measure | Target |
| --- | --- |
| Launch to a usable editor, 10 tabs restored | 500 ms or less |
| Key press to frame submitted, 95th percentile | 8 ms or less |
| Completion list computed, 95th percentile | 10 ms or less |
| Completion list computed, worst case | 50 ms or less |
| Load cached catalog | 200 ms or less |
| Introspect names and current schema, excluding server and network time | 1 s or less |
| Scroll a 100,000-row result | 60 frames per second |
| Overhead added to a query’s own time | 20 ms or less |
| Memory when idle, large catalog loaded | 250 MB or less |

Measure against a generated catalog of 5,000 tables and 100,000 columns, with a 2,000-line file open. Benchmark `sql` with `criterion` for timings. In CI, fail the build when completion needs over 20% more CPU instructions, because timings vary on shared machines.

## Milestones and acceptance

Build in this order, and start a milestone only when the previous one’s checks pass.

1. **Milestone 0: UI trial.** A throwaway app with the editor and grid. Done when:
   - a custom completion popup and gray inline text both work while typing, and Tab accepts each
   - a 2,000-line file and a 100,000-row grid meet the performance targets
   - it builds and runs on an Apple silicon Mac, and the lowest working macOS version is recorded and set as the app’s minimum
2. **Milestone 1: completion engine.** The `sql` and `catalog` crates, plus a small command-line tool that prints suggestions for a query containing `|`. Done when:
   - all required and additional test cases pass
   - fuzzing for 10 minutes finds no panic or hang
   - completion meets its time targets
3. **Milestone 2: connection and introspection.** Done when:
   - the command-line tool connects from a saved profile or a JDBC URI, directly and through an SSH tunnel to a test container, and gives correct suggestions; a changed SSH host key is refused
   - the cache, stale state and refresh after DDL work; a small fake engine, used only in tests, connects, introspects and returns rows without changes to app or catalog
   - a search of config files and logs finds no password
4. **Milestone 3: editor and tabs.** Done when:
   - live completion works in the app, including during introspection
   - every row of the tab table behaves as described
   - force-quitting while typing loses at most the last second of text
5. **Milestone 4: running and results.** Done when:
   - cancelling `SELECT SLEEP(60)` returns within 1 second and the session still works
   - two tabs keep separate transactions
   - exact values survive display, copy and CSV export
6. **Milestone 5: finish.** Done when:
   - every listed state is designed, light and dark themes are complete, and a new theme file works without rebuilding the app
   - all performance targets pass and a signed and notarized app installs on a clean Mac
   - the README covers setup, building and known limits

**Version 1 succeeds** when nobody needs another client to write a query. There is no trial period (`DECISIONS.md` entry 146).

### Instructions for the implementing agent

- Commit in small steps, each with passing tests.
- When this document is silent, choose the simpler option and note it in `DECISIONS.md`.
- Ask the owner before adding a feature, dropping a requirement or changing a fixed decision.
- Use only local test databases. Never connect to the owner’s work servers.
- Report measured numbers at the end of each milestone, including any that miss their target.

## Decisions for the owner

The agent can start with the defaults below. Changing them later costs more.

- [x] **Who owns the code?** Decided: the owner does.
- [x] **May this client be used on the employer’s databases?** Decided: yes, by the owner. Implementing agents still use local test databases only.
- [x] **Which license?** Decided: PolyForm Strict 1.0.0 with a permission for one's own changes, and a paid license for work (`DECISIONS.md` entry 143). Outside contributions wait for a contributor agreement.
- [x] **Product name?** Decided: Raptor, kept in one constant. Check trademarks and domains before release.
- [ ] **Oldest macOS version?** Decided: the lowest version the chosen libraries support. The UI library documents macOS 15; Milestone 0 confirms it.
- [ ] **Apple Developer membership?** Needed to sign and notarize the public download. Not needed to build and run locally.
