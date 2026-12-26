# TRD: Raptor, phase 2

> How to build the [PRD for phase 2](PRD-phase-2.md). The [TRD](TRD.md) still holds, with all its requirement IDs. This page adds to it and names each place where it changes.

Dec 26, 2026 · Approved by the owner

The points marked **Check first** were not verified while writing this. Settle them at the start of the task, before anything is built on them.

## What stays

- The crates and their links (ARC-1 to ARC-5), except one new crate, `mcp`, in M9.
- One entry point and one policy gate. Each feature below that acts on a server is a `Command`.
- `sql` and `catalog` stay pure. Formatting, refactoring, placeholders and generated SQL live there and are tested without a server.
- `ui` and `app` ask for capabilities and never for an engine by name.

## Changes to shared contracts

These touch files that several tasks use. Each comes with the first task that needs it, in a commit of its own at the start (`DECISIONS.md` entry 151).

| Contract | Change | Needed by |
| --- | --- | --- |
| `Command::Run` | Gets `values`, the values for placeholders | M6 |
| `Refusal` | Gets `NeedsValues`, with names, places and what fits, and `BadValue`. `NeedsConfirmation` also has the filled texts | M6 |
| `EventKind::StatementStarted` | Gets `filled`, the text that was sent if it had values | M6 |
| `Command` | Gets `Explain`, `SearchResult`, `FilterResult`, `Define` | M6 |
| `Selection`, `Command::ExportResult` | Get `view`, which names the order and filter that positions belong to | M6 |
| `EventKind`, `ServiceError` | Get `Searched`, `Arranged` and `Rearranged`. `Exported` has `hidden`, the rows that a filter left out | M6 |
| `Refusal`, `EventKind` | Get `NoPlan`, with the reason, `MayRunFunctions`, with the text that a yes is for, and `Explained`, with the tree and the server's text | M6 |
| `EventKind` | Gets `Defined`, with a place in the text or an object of the catalog | M6 |
| `Engine`, `Session` | `Engine` gets `explain` and `read_plan`, and `Session` gets `plan` | M6 |
| `Language` | Gets `placeholders`, `fill`, `value_hint`, `explainable` and `define`; later `format` and `refactor` | M6, M8 |
| `Capabilities` | Gets `explain` and `guards_every_plan`; later `edit_rows` and `design_tables` | M6, M10, M11 |
| `ColumnMeta`, `Session` | `ColumnMeta` gets `origin`: the schema, table and column name, or the server's numbers for them. `Session` gets `origins`, which looks them up | M7, M10 |
| `Language` | Gets `row_source`, which checks an origin against the text | M7, M10 |
| `Command` | `ExportResult` gets `format` and `names`, like `CopyResult`. New is `PinResult`, and `CloseResult` gets `unless_pinned` | M7 |
| `Command`, `EventKind`, `ServiceError` | Get `FollowKey`; `Keys` and `ReadingStructure`; `NoKey`, with the reason | M7 |
| `Session` | Gets `shield` and `unshield`, which keep an error from ending the user's transaction | M7 |
| `Actor` | Gets `Agent` | M9 |

- **CTR-1:** A new `Command` also needs its name in the `Debug` output, which must not show SQL or values (SEC-2).
- **CTR-2:** New fields in saved files are optional. Old files load, and unknown fields are kept.
- **CTR-3:** The command-line tool gets each new command that makes sense without a window, so that the service keeps two real users (ARC-5).

## M6: daily writing

### Parameters

- **PAR-1:** `sql` finds placeholders with its lexer, never with a text search. MySQL's `?` and PostgreSQL's `$1` are tokens already; `:name` is new in both.
- **PAR-2:** `:name` must not match `::` casts, `:=`, or the colon of an array slice such as `a[1:n]`. In doubt it is not a placeholder. In a slice, the user can write `a[1:(:n)]`.
- **PAR-3:** `fill` puts literals into the text, using `quote_text` for the connected server's settings. A number must be exactly one number token, with an optional sign. There is no way to enter raw SQL.
- **PAR-4:** Prepared statements are not used. They would need a second way of running in both engines, and do not allow a placeholder in every place.
- **PAR-5:** The gate inspects the **filled** text, and an approval holds that text (`DECISIONS.md` entry 92). Checking the text with placeholders would let a value change what was approved.
- **PAR-6:** `Run` without the needed values is refused with `NeedsValues`, and nothing is sent. This works like `NeedsConfirmation`, so every front end can ask in its own way.
- **PAR-7:** Error positions from the server are in the filled text. Map them back before underlining.
- **PAR-8:** Completion and error underlines treat a placeholder as a value of unknown type.
- **PAR-9:** Values live in the memory of the tab. The history keeps the filled statement, under the rules of entries 111 and 112.
- **Test:** fuzz `fill` with random values and server settings. The filled text must have the same tokens as before, with one literal for each placeholder; a sign may precede a number.

### Explain

- **EXP-1:** `Engine` builds the statement for a plan and reads the answer into a neutral tree: operation, object, index, estimated rows and cost, and measured values if there are any. The formats of the servers stay in the engine modules (ARC-4).
- **EXP-2:** MySQL answers `EXPLAIN FORMAT=JSON`, and PostgreSQL `EXPLAIN (FORMAT JSON)`, which 9.0 has. The JSON of MySQL 8.0 and 8.4 is the same. 9.7 prefers another form, with one tree of steps that name themselves, and still writes the older one on request. Measured plans of MySQL are text (`DECISIONS.md` entry 166).
- **EXP-3:** Unknown parts of a plan are kept as text. If the plan cannot be read at all, show the server's answer. This is never an error.
- **EXP-4:** Plain Explain passes the gate as a request of its own, which allows any statement that the server can explain without running it. The classifier calls the plan of a write `Unknown` (MySQL) because stored functions in derived tables may run. So on a read-only profile, a plan is allowed only for reads.
- **EXP-4a:** The text alone does not show what a server runs while it plans. So the gate asks about functions that `sql` does not know, with `MayRunFunctions` (`DECISIONS.md` entries 183 and 184), and `Session::plan` makes sure that the server cannot write (`DECISIONS.md` entries 161 to 163). Never send a plan with `Session::run` unless the statement may run.
- **EXP-4b:** **Known gap:** on MySQL, a function that a view hides can still change a temporary table while the server plans, because a transaction that only reads allows that. The owner accepts it (`DECISIONS.md` entry 185).
- **EXP-5:** Explain and Run is judged as the statement itself, including the question about a missing `WHERE`.
- **EXP-6:** It runs in the tab's session, so temporary tables are visible, and without a row limit (`DECISIONS.md` entry 89). Plans are not in the history. Explain and Run is.

### Find and filter

- **FND-1:** Searching runs in the background over the stored bytes and can be cancelled. It ignores case like sorting does (entry 86).
- **FND-2:** A filter is a row order with rows left out, so it extends what sorting has (RES-5) and moves no data. Sort and filter combine.
- **FND-3:** Rows that arrive later are searched as they come.
- **FND-4:** `NULL` never matches text. "Filter by This Value" on a `NULL` finds `NULL`.
- **FND-3a:** `Results::push` searches new rows before anybody hears of them, so the rows, the filter and the number of matches always agree.
- **FND-5:** It matches what the grid shows, including `0x…` for bytes, but the whole value and not the part that fits into the cell.

### Go to definition

- **DEF-1:** `Language::define` takes text, cursor and catalog, and returns a place in the text, an object of the catalog, or nothing. It uses the scope that completion already works out.
- **DEF-2:** If two sources fit, it returns nothing.
- **DEF-3:** The kit's editor gives the text position of a mouse event (`index_for_mouse_position`), so Cmd+click works like the shortcut (`DECISIONS.md` entry 180).

### Favorites

- **FAV-1:** `Favorite` gets an optional `engine`, with the name that profiles save. Missing means all databases. The file's version stays.
- **FAV-2:** `app` filters before it hands favorites to completion. `sql` does not learn about engines.
- **FAV-3:** An alias stays unique across all favorites. This keeps entry 135 true and avoids surprises when a profile changes its engine.

## M7: results

- **OUT-1:** Clipboard and file use the same writers in `app/src/results/copy.rs`. Files are written in pieces, never built in memory.
- **OUT-2:** Write beside the target, then rename. A failed export leaves the older file as it was.
- **PIN-1:** A pin belongs to `app`: closing results for the next run (`CloseResult` with `unless_pinned`) skips pinned handles. `PinResult` takes effect when it is sent, because the next run may come right behind it. The caps of RES-2 count them.
- **PIN-2:** At the cap, the message names the pinned results as something the user can close.
- **ORG-1:** The origin of a column comes from the protocol, not from reading the query. MySQL sends schema, table and column names. PostgreSQL sends the number of a table and column, which must be looked up. Do that when it is needed, not for every result.
- **ORG-2:** No origin, no feature. Expressions, unions and views have none, or name the view.
- **ORG-3:** The text of the statement can take an origin away, but never give one. MySQL sends a wrong column name behind a derived table, and PostgreSQL does not tell two uses of a table apart. `Language::row_source` says what the text confirms (`DECISIONS.md` entries 186 and 188).
- **ORG-4:** `Session::origins` looks origins up, in the session that has read the result. It leaves out temporary tables of MySQL that hide a table (`DECISIONS.md` entry 187).
- **NAV-1:** `app` builds the `SELECT` from the catalog's foreign keys, with quoted names and literals and a row limit. It passes the gate like any other statement.
- **NAV-2:** It runs in the tab's session and adds a result without closing the others. If the tab is busy, the action is not available.
- **NAV-3:** The catalog knows which tables reference a table (`referenced_by`). If that schema's structure is not loaded, load it first and say so. A key into a table can be declared in any schema, so all of them are needed then.
- **NAV-4:** An error of a query that the user has not written must not end their transaction, as every error does in PostgreSQL. `Session::shield` sets a savepoint there.
- **NAV-5:** `Command::FollowKey` names a cell and never a value or a table. `app` works out the rest from the stored result, so a front end cannot send it anywhere else (`crates/app/src/keys.rs`).

## M8: editor

- **FMT-1:** The formatter is our own, in `sql/src/query`, on the lexer and parser that exist, for both dialects.
- **FMT-2:** Before returning, compare tokens before and after. They must be the same, apart from space and the case of keywords. If not, return the text unchanged. This check ships in the release build.
- **FMT-3:** Statements with gaps from error recovery, past the limits of CMP-2, or with executable comments are left alone.
- **FMT-4:** The body of a routine is left as it is.
- **FMT-5:** It returns edits, not a new document, so the cursor and undo survive.
- **REF-1:** Refactorings are pure functions that return edits or a reason for refusing. They use the scope from completion.
- **REF-2:** Refuse if a new name collides in any scope that sees it, or if any name in the statement is not resolved.
- **REF-3:** Extracting to a CTE refuses correlated subqueries, and servers without CTEs.
- **Budget:** format a statement of 1,000 lines within 50 ms.

## M9: MCP

"Future MCP support" in the [TRD](TRD.md) is the specification: MCP-1 to MCP-12, the tools and the design. MCP-6 ends with this milestone. In addition:

- **MCP-13:** A new crate, `mcp`, depends only on `app`, like `cli`. Update ARC-1, ARC-2 and `scripts/check-arch.sh` in the same commit.
- **MCP-14:** `Actor::Agent` has rules of its own in the gate, as a list of what is allowed. A command that is not on it is refused, including every future one.
- **MCP-15:** The helper's Unix socket is between two processes of the same user. It has nothing to do with the rule against Unix sockets for SSH tunnels, which stays.
- **MCP-16:** Choose the version of `rmcp` and of the protocol when the work starts, and check both then.
- **Order:** threat review, schema tools, `explain_query` (from EXP-1), `run_read_query`, `propose_sql`.

## M10: data

### Editing

- **EDT-1:** Changes are a separate layer over the stored result, kept in `app`. The result itself never changes.
- **EDT-2:** Editing needs, for every column that is changed, an origin (ORG-1) in one base table, and a key whose columns are all in the result: the primary key, or a unique key whose columns cannot be `NULL`. The catalog's structure must be loaded and not stale.
- **EDT-3:** Each `UPDATE` and `DELETE` names the key and the old values of the changed columns. Compare `NULL` safely, and do not compare floating-point columns.
- **EDT-4:** Every statement must affect exactly one row. Otherwise roll back everything. **Check first** whether MySQL counts found or changed rows with the driver's flags, because setting a value to itself changes none.
- **EDT-5:** Without an open transaction, start one, apply, and commit. In an open transaction, use a savepoint and leave the commit to the user.
- **EDT-6:** Refuse tables that cannot roll back, such as MyISAM. The engine module says which they are.
- **EDT-7:** If the connection is lost during the commit, the outcome is unknown. Say that, keep the changes, offer to read the rows again, and never apply again by itself (RUN-7).
- **EDT-8:** Values travel as text (API-4) and become literals through `Language`. The server checks the type.
- **EDT-9:** After applying, read the changed rows again by key, because triggers and defaults may have changed them.
- **EDT-10:** The new command passes the gate as a write. The reviewed text is the approval: if the statements differ from what was shown, refuse.

### Charts

- **CHT-1:** `app` turns rows into points in the background. `ui` only draws them.
- **CHT-2:** Reduce to at most a few points for each pixel, keeping the lowest and highest, so that peaks stay visible.
- **CHT-3:** Floating point is allowed for drawing positions only. Labels show the exact text (API-4).
- **CHT-4:** Colors come from the theme: add a series of chart colors to every built-in theme, with the contrast test.
- **CHT-5:** **Check first** what the kit offers for charts, and wrap it as UI-1 demands. Add no web view.

## M11: schema

- **ERD-1:** The diagram is computed from a catalog snapshot, off the main thread. The same snapshot gives the same picture.
- **ERD-2:** Draw only what is visible. Refuse more than 200 tables, and suggest starting from one table.
- **DSG-1:** The designer edits a neutral description of a table. The engine's module in `sql` turns the difference between two descriptions into statements.
- **DSG-2:** Read the table again before computing a change, so that it is not based on a stale schema.
- **DSG-3:** Anything the description cannot hold, such as partitions or generated columns at first, makes the table read-only in the designer. Never drop it silently.
- **DSG-4:** The output opens in a tab. There is no command that runs it.
- **Test:** build each table of the lab from its description, introspect it and compare.

## M12: servers

- **SRV-1:** MariaDB is an engine of its own to the user, but shares the MySQL modules. Differences are settings of the dialect and the introspection queries, decided by the server's version text.
- **SRV-2:** If a MySQL profile reaches MariaDB, or the reverse, say so and offer to change the profile. Do not guess silently.
- **SRV-3:** MariaDB's words and functions come from its own manual, like those of MySQL (CMP-7).
- **SRV-4:** Extend the test lab and the failure suite with MariaDB's supported long-term releases. Name the exact versions when the milestone starts.
- **IAM-1:** A profile can name a program and its arguments that print a password. Run it directly, not through a shell, with a time limit of 30 seconds.
- **IAM-2:** Keep its output in the secret type (SEC-1), for one login only. Never write it to the Keychain or a log, and leave its error output out of logs.
- **IAM-3:** Ask before a command runs for the first time, and again if it has changed. Store the approval outside the profile file, because that file can be copied from elsewhere or synced.
- **IAM-4:** Some of these logins send the password in clear text inside TLS. Allow that only with verified TLS, and refuse otherwise.
- **IAM-5:** Each new session needs a fresh password, including the one for cancelling. Test a cancel after the first password has expired.

## M13: AI

Claude answers in one of two ways, behind one small interface in `app`: through the user's Claude Code, or through the Claude API with a key.

**What Anthropic allows** (its [legal page](https://code.claude.com/docs/en/legal-and-compliance), read on 26 December 2026): another company's app may not offer a Claude.ai login, nor collect or pass on its tokens. Its own VS Code extension may, because it is Anthropic's. A user may sign in to the unmodified Claude Code with their own plan, also where a product runs it. The page also forbids routing requests through plan credentials on behalf of users, so **ask Anthropic to confirm our use before a release has it**. Two other official ways do not fit: "Sign in with Claude" only tells who somebody is, and Linked billing excludes accounts that have only a subscription.

- **AIF-1:** One module builds the request from an allowed list of fields. Rows, values from results, hosts, users and secrets have no way into it.
- **AIF-2:** SQL text can hold values that the user typed. The preview shows everything that Raptor sends, and the first request for each profile needs a yes.
- **AIF-3:** Table comments and Claude's answers are untrusted text. An answer can only become text in a tab.
- **AIF-4:** Raptor runs the installed `claude` program as Anthropic publishes it, and never bundles or changes it. `claude auth status` tells whether somebody is signed in, and `claude auth login` starts the login. Raptor never reads the program's stored credentials.
- **AIF-5:** A request is `claude -p` with all tools off (`--tools ""`), no MCP servers (`--strict-mcp-config`), none of the user's customizations (`--safe-mode`), and nothing saved (`--no-session-persistence`), in an empty folder. The answer comes as `stream-json`. These flags exist in version 2.1.358; find the oldest version that has them and ask for an update below it.
- **AIF-6:** Do not use `--bare`: it ignores the login of a plan. The documentation says that it will become the default for `-p`, so **check first** how to keep the login then.
- **AIF-7:** The request goes through standard input, never through arguments, which other programs can see (`DECISIONS.md` entry 51). It is started directly and not through a shell. It has a time limit, and Cancel ends the program.
- **AIF-8:** An app started from the Finder has a short `PATH`. Look in the usual places for `claude`, and let the user choose the file.
- **AIF-9:** If the environment holds an `ANTHROPIC_API_KEY`, Claude Code may bill that key instead of the plan. Leave it out of the program's environment, and show which account is used.
- **AIF-10:** With a key, call the Messages API with streaming. The key is a new kind of secret in the Keychain. The default model is Claude Opus 5.6 (`claude-opus-5-6`), which the user can change. Anthropic keeps requests to it for 30 days, so say that in the form. **Check first** whether the official Rust SDK fits: it is in beta and needs Rust 1.94.1.
- **AIF-11:** Handle a refusal and an answer that was cut off as states of their own, and offer no half statement as finished.
- **AIF-12:** Say "Claude Code" and "Claude" only as plain text, never in the name of a feature or with a logo, as the legal page asks.
- **AIF-13:** Nothing is started or sent while the feature is off. Update SEC-2, the README's "Your data" and the claim that Raptor talks only to the user's servers.

## M14: sync

- **SYN-1:** `store` gets a second root folder for favorites, themes, settings and profiles. Everything else stays local.
- **SYN-2:** Files may change at any time, appear late or be incomplete. Detect changes by content (FIL-5) and never replace a file that makes no sense (entry 138).
- **SYN-3:** Compare with the last version seen on this Mac. If both sides changed one item, keep both.
- **SYN-4:** Before turning it on, say that connection names, hosts and user names go into that folder.
## Security review

| Feature | New danger | Answer |
| --- | --- | --- |
| Parameters | A value changes the statement | PAR-3, PAR-5, fuzzing |
| Explain | A plan that runs a write | EXP-4, EXP-5 |
| Following a key | A value from the data changes the query | It becomes a quoted literal, and the text must be a single read. `NAV-1`, `NAV-5` |
| Editing | A wrong or doubled write | EDT-2 to EDT-7, EDT-10 |
| MCP | An AI client writes or leaks | MCP-7 to MCP-14, threat review |
| IAM | A copied profile runs a program | IAM-1, IAM-3 |
| AI | Data leaves the Mac, or Claude Code acts on its own | AIF-1, AIF-2, AIF-5 |
| Sync | Hosts and names in a shared folder | SYN-1, SYN-4 |

## Performance budgets

The budgets of version 1 stay and are measured again at each gate. New ones:

| Measure | Target | Milestone |
| --- | --- | --- |
| Filter or search 100,000 loaded rows of 12 columns | 200 ms | M6 |
| Format a statement of 1,000 lines | 50 ms | M8 |
| First drawing of a chart with 100,000 rows | 200 ms | M10 |
| Diagram of 200 tables | 1 s | M11 |

These are design targets. Only the first was measured: 2 to 5 ms for short values and up to 83 ms for texts of 500 letters ([M6-4](tasks/M6-4-find-filter.md)).

## Tasks

Each becomes a document in [tasks](tasks/README.md) when its milestone begins, in the form that version 1 uses.

| Task | Builds | Mainly in | After |
| --- | --- | --- | --- |
| **M6-1** Contracts | Task documents for M6, favorites for one engine | `app`, `sql`, `store` | Nothing |
| **M6-2** Parameters | PAR | `sql`, `app`, `ui` | M6-1 |
| **M6-3** Explain | EXP | `db`, `app`, `ui` | M6-1 |
| **M6-4** Find and filter | FND | `app/results`, `ui/results` | M6-1 |
| **M6-5** Go to definition | DEF | `sql`, `ui/editor` | M6-1 |
| **M7-1** Column origins | ORG | `db`, `app` | M6 gate |
| **M7-2** Export and pins | OUT, PIN | `app/results`, `ui/results` | M6 gate |
| **M7-3** Follow a key | NAV | `app`, `ui/results` | M7-1, M7-2 |
| **M8-1** Formatter | FMT | `sql/query`, `ui/editor` | M7 gate |
| **M8-2** Refactoring | REF | `sql/query`, `ui/editor` | M8-1 |
| **M9-1** Threat review | A document | `docs` | M8 gate |
| **M9-2** Helper and schema tools | MCP | `mcp`, `app` | M9-1 |
| **M9-3** Queries and proposals | MCP | `mcp`, `app`, `ui` | M9-2 |
| **M10-1** Change layer and applying | EDT | `app`, `sql`, `db` | M8 gate |
| **M10-2** Editing in the grid | EDT | `ui/results` | M10-1 |
| **M10-3** Charts | CHT | `app`, `ui` | M8 gate |
| **M11-1** ER diagrams | ERD | `catalog`, `ui` | M10 gate |
| **M11-2** Table designer | DSG | `sql`, `ui` | M10 gate |
| **M12-1** Password command | IAM | `db`, `store`, `app`, `ui` | M8 gate |
| **M12-2** MariaDB | SRV | `db`, `sql`, lab | M8 gate |
| **M13-1** AI | AIF | `app`, `ui` | M9 gate |
| **M14-1** Sync | SYN | `store`, `app`, `ui` | M8 gate |

M6-2 to M6-5 can run in parallel once M6-1 is merged. All of them add to `actions.rs` and the results area, so merge one at a time.
