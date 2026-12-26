# Decisions

Choices made where the PRD and TRD are silent or disagree. Append new entries at the end: what, why, and the task.

1. **The product is named Raptor** (owner, 24 Dec 2026). Keep it in one constant. Trademark and domain checks are still due before release.
2. **The command-line tool is a seventh crate, `cli`.** The PRD lists six crates, and the TRD requires a second front end over `app`. It is a thin binary that depends only on `app`. Packages are named `raptor-<crate>`, in `crates/<crate>`.
3. **Structure (stage 2) loads for every visible schema in the background**, current schema first, following CAT-7. The PRD loads other schemas only when expanded or referenced, but its own `JOIN` test needs foreign keys from `billing` before anyone mentions it.
4. **Secrets use the `secrecy` crate's string type.** `db` and `store` both handle secrets but may not depend on each other. This satisfies SEC-1 without a new link.
5. **`app` re-exports the types front ends need** (limits, completion items, catalog views), because `ui` and `cli` may depend only on `app`.
6. **Results are stored in `app`.** `db` streams row batches and `app` keeps the blocks, sorts and exports. The TRD does not name an owner.
7. **The JDBC URI parser lives in the MySQL module of `db`**, because its parameters are MySQL-specific (ARC-4). `app` turns its output into a profile.

8. **Performance gates use the owner's M3 Pro with 36 GB for now** (owner, 24 Dec 2026). The targets were first written for a base M1 MacBook Air and stay the same. Name the machine in every report, and do not claim the numbers hold on an M1: this Mac is faster, so a narrow pass here may be a miss there.
9. **Full Xcode may be installed if the UI library needs it** (owner, 24 Dec 2026). Try a supported option without it first. The owner may have to sign in with an Apple ID or enter a password.
10. **Join suggestions are based on declared foreign keys** (owner, 24 Dec 2026). Do not infer joins from column names in version 1.
11. **The owner owns the code and may use Raptor at work** (owner, 24 Dec 2026). Agents still use only local test databases and never connect to work servers.
12. **Rust is 1.100.1, installed through Homebrew's `rustup`** (M0-1). The TRD says 1.91 is enough, but `gpui_util` 0.3.0 fails on 1.92 because it uses `slice::as_array`, and it declares no minimum. `rustup` is keg-only, so it sits beside Homebrew's Rust without replacing it. Upgrading Homebrew's Rust instead would also have upgraded nine shared packages. `rust-toolchain.toml` holds the version.
13. **`mysql_async` and `russh` use `ring`**, not the default `aws-lc-rs`, so there is one crypto library and no C build with CMake (M0-1). `russh` features leave out DSA, 3DES and CBC.
14. **The macOS build uses `gpui`'s runtime shaders**, which `gpui-kit` 1.1.0 already turns on. Full Xcode is not needed (M0-1).
15. **Raptor draws its own completion popup** over the kit's editor, because the kit's popup resets the selection on every update (M0-2, UI-5). Highlighting uses our own lexer (CMP-6), so no tree-sitter grammar is linked.
16. **The minimum macOS version is 15, not yet tested** (owner, 25 Dec 2026). The trial ran only on 26.5.1. `M5-3` must run the app on macOS 15. The value lives in `.cargo/config.toml`.
17. **The 8 ms typing target excludes the wait for the display's next refresh** (M0-2). It covers handling the key plus drawing and submitting the frame. Counted with the wait, no app could meet it on a 60 Hz display, which is the problem TRD finding 9 set out to fix. Report both numbers.
18. **Changes to the TRD's starting signatures** (M1-1):
    - `Language` values are built for one server's settings, because reserved words, quoting and the end of a string depend on the version and `sql_mode`. The trait gained `tokens` (highlighting), `diagnose` (underlines) and `inspect`. `inspect` returns the statement kind plus two checks that `app` needs: every row affected, and transaction mode changed. `classify` is a shortcut over it.
    - `Statement` carries a `RunId` and `Canceller::cancel` takes one, so a late cancel cannot hit the next statement (RUN-4).
    - `Transport::open` returns `DbError`, not a `TransportError`. Its stage already tells SSH and database failures apart.
    - `Route` keeps its tunnel open until the last clone is dropped, so sessions hold their route (CON-3).
    - `ConnectSpec` has no address. The address comes from the `Route`.
    - `events()` returns a new stream for each caller, and each stream gets every event.
19. **`StatementKind::Write` covers everything that reaches outside the session**, such as `CALL`, `KILL`, `SET GLOBAL`, `LOCK TABLES` and `INTO OUTFILE`. A read-only profile then allows only `Read` and `Session`, minus transaction mode changes (SEC-3, M1-1).
20. **Types that hold user data hide it in `Debug` output** (commands, events, errors, statements, connection details), so a careless log line cannot leak it (SEC-2, M1-1).
21. **`async-channel` carries events and result rows.** It works with any async runtime, so `app` and front ends need no Tokio (M1-1).
22. **Load stages are `Names` and `Structure` per schema; the source stage is per object.** Definitions load one at a time on demand, so a schema-wide "source" stage would never be reached (CAT-4, M1-2).
23. **Schema, table and trigger names follow `lower_case_table_names`; column, index and routine names always ignore case.** That is how MySQL compares them (CAT-5, M1-2).
24. **If a stage 1 refresh finds different names, that schema returns to `Names`** until stage 2 runs. Known columns stay usable, but nothing is reported as missing meanwhile (CAT-4, M1-2).
25. **A query that calls a function which is not built in is `Unknown`**, not a read. A stored or loaded function can change data. The cost: a read-only profile refuses `SELECT my_function()`. Built-in names come from the 8.0 and 9.7 manuals (API-2, M1-3).
26. **Locking reads, `GET_LOCK` and `INTO OUTFILE` count as writes.** `SELECT ... INTO @variable` and `:=` count as `Session`, which also lets MCP refuse them later (MCP-8, M1-3).
27. **An unfinished string is not repaired.** It runs to the next quote, as it does for the server, and the statement counts as `Unknown`. Guessing where it should end could turn part of a string into a statement and run it. "A broken statement must not affect the next one" therefore holds for wrong syntax, but not for a missing quote (PRD "Working out scope", M1-3).
28. **Doubt becomes `Unknown`.** This covers comments for newer servers (`/*!99999`), nested executable comments, `$$` quotes and unbalanced parentheses, because servers differ on them or the known version may be out of date (M1-3).
29. **Columns and enum values keep their defined order; sources keep the order the query names them.** Everything else that ties is alphabetical. The PRD ranks ties alphabetically, but its own first case expects `id, name, email`, which only the table's order gives. Foreign keys (ranking step 4) order tables, not columns (M1-4).
30. **A suggestion's label is the bare name**, without quotes, table or schema. `insert` has what the query needs, and `detail` tells two equal labels apart. Enum values and join conditions are labelled exactly as inserted (M1-4).
31. **Only a keyword that a table name follows opens the popup on a space**: `FROM`, `JOIN`, `UPDATE`, `INTO`. After `ON` nothing opens, which leaves room for the gray join condition; an open popup would always hide it (M1-4).
32. **The parser knows the cursor.** The token there counts as a name wherever one could stand, and even a complete keyword does while the cursor touches it. This finds out what fits in the same pass, without rules on the text before the cursor (M1-5).
33. **Past the limits in CMP-2, the statement is not parsed at all**, also not for error underlines. 128 levels fit a 512 KB stack, so completion can run on any macOS background thread (M1-5).
34. **`MySql::describe_scope` is public**, outside the `Language` trait, to print the scope for debugging. Its output shows names from the query, so it must not be logged (SEC-2, M1-5).
35. **While typing where an alias could stand, the popup needs two letters** (M1-7). After `FROM customers`, the user often writes `c` and Enter. With a popup open, Enter would insert `CROSS JOIN` instead.
36. **Keywords and built-in functions match by their start or word starts, never fuzzily.** With hundreds of them, a fuzzy match is nearly always noise. Before anything is typed, only about 30 common functions are offered (M1-7).
37. **A call is inserted with its parentheses**, with the cursor between them if it takes arguments. `CompletionItem::cursor` says where (M1-7).
38. **Values in `INSERT ... VALUES (` and after `LIMIT` offer no columns**, because a column there is nearly always a mistake (M1-7).
39. **Async work of `app` runs on the runtime in `db`**, through `raptor_db::spawn`. So `app` stays free of Tokio, as the TRD asks, and needs no second runtime (M2-4).
40. **All profiles share one file**, `profiles.toml`, so it is easy to copy and compare. A file that is damaged or newer is never overwritten (M2-2).
41. **A log line can hold only texts from the source code, and numbers.** The type system then enforces SEC-2, instead of a filter that could miss something. The same goes for crash reports, which leave out the panic's text (M2-2).
42. **A known SSH host with a new type of key is refused like a changed key.** `ssh` only warns there, but an attacker could use it to be taken for an unknown host. The client asks for the known types first, so an honest server is not affected (CON-5, M2-5).
43. **From the SSH config, only the settings that the PRD lists are used.** `Include`, `Match`, `IdentityAgent` and others are reported as ignored (M2-5).
44. **An SSH password also answers one hidden question** (`keyboard-interactive`), because many servers, including macOS, ask that way. A second question, such as a one-time code, is refused (M2-5).
45. **`SchemaDef` says whether its names ignore case.** MySQL compares names in `information_schema` without case even where other names are case-sensitive (M2-6).
46. **Only the comments of the system schemas are left out of the built-in metadata**, and a user sees only those of the four schemas that the server shows (M2-6).
47. **A question to the user belongs to a job, and the job waits for `Answer`.** There is no time limit, and only a front end can answer (M2-7).
48. **DDL refreshes whole schemas, not single objects**: the current one and every schema whose name occurs in the statement. One schema takes 8 queries, and this cannot miss an object that the statement changed indirectly. Foreign keys in a schema that is not named are updated by its next refresh (M2-7).
49. **Commands and events carry secrets in the type `Secret`**, which can be serialized, because a form must hand over a password somehow. It hides itself in `Debug` output (API-4, SEC-1, M2-7).
50. **An unsaved profile leaves nothing on disk**, also no schema cache (M2-7).
51. **The CLI refuses a URI with a password in it**, because other programs can see arguments and shells keep them (M2-7).
52. **New direct dependencies:** `async-lock` in `app` and `rustix` in `cli` (to hide a typed password). Both were in the tree already (M2-7).
53. **Commands run one at a time, in the order they were sent**, except those that must not wait: completion, describing, cancelling, answering and closing tunnels. Slow work, such as connecting, is handed over and does not hold up the next command (M2-8).
54. **While typing goes on, text is written every 0.9 s**, not every second, so that with the time for writing a crash loses at most one second (M3-2).
55. **Saving copies a file's metadata with the system's `cp -p`.** Rust's own copy loses access lists, and the system call for it needs `unsafe`, which this workspace forbids (M3-2).
56. **An empty scratch file is deleted when it is closed**, instead of going to the closed list (M3-2).
57. **A file over 64 MB is not opened, and a file that is not UTF-8 is read as UTF-16 if it is marked so, else as Latin-1**, read-only (M3-2).
58. **M3-2 was done before M3-1**, because the window restores its layout from the session file.
59. **Files, session and settings are one command, `File(...)`**, which runs on its own thread, in order, and only for the window (M3-1).
60. **A theme file is TOML, and only names what it changes.** The rest comes from the built-in theme of the same appearance. A misspelled name is an error, so that it does not go unnoticed (M3-1).
61. **The bundled font is JetBrains Mono without ligatures** (2.304, Open Font License), so that `!=` and `>=` look as typed (M3-1).
62. **Events wait at most 8 ms for the next batch**, one frame at 120 Hz. The first after a pause is applied at once (CNC-5, M3-1).
63. **Shortcuts the PRD does not list**: Cmd+1/2/3 for tree, editor and results, Ctrl+Tab between tabs, Cmd+K and Cmd+Shift+K to choose connection and schema, Cmd+R to refresh the schema, Cmd+plus, minus and 0 for text size (M3-1).

64. **The suggestion list is ours; the kit's stays empty (M3-3).** The kit's list loses the selection when it is updated (UI-5). Our provider always answers it with nothing and draws our own list. Gray text still goes through the kit, which already handles Tab for it.
65. **One `Inspect` command per document state (M3-3).** It returns tokens, statements and unknown names together. Only one runs at a time per editor; until it answers, colors and underlines move with the text.
66. **A Tab or Enter that comes before its list waits for it (M3-3).** The alternative is to take a suggestion for the word as it was one letter ago. If the answer has no suggestion, or the user types on, the key still does its usual work, so an Enter is never lost.
67. **Pasting opens no list, and deleting only updates an open one (M3-3).** The PRD names typing as the trigger.

68. **The rules for tabs are a state machine without any work of its own** (`Tabs` in `app`). It gets events and returns steps for the front end. So every rule is tested without a window (M3-4).
69. **Quitting never asks about unsaved changes.** They are backed up and are there at the next start, with their mark (M3-4).
70. **A new tab takes the connection and schema of the tab in front** (M3-4).
71. **"Keep My Version" is asked once per change by another program.** After it, Save replaces the version that the user was told about, but asks again if the file has changed once more (M3-4).
72. **Save As refuses a file that is open in another tab**, because two tabs would then write to it (M3-4).
73. **Closing the window quits the app**, since there is only one window (M3-4).
74. **A scratch tab whose text cannot be written, such as on a full disk, asks before it closes** (M3-4).
75. **The connection of the tab in front connects by itself**, once per start, also after a restart of the app. The PRD restores a tab's connection, and suggestions need the schema. Nothing is run (M3-5).
76. **A form without a password asks for one at login**, also for a database user that has none. An empty answer that is remembered ends the question (M3-5).
77. **A URI can be pasted into the Host field as well**, because people do that. A pasted URI that cannot be read stays in view only if it holds no user or password (M3-5).
78. **Comment, details and definition of an object open in a panel**, with Space or "Show Details". This reads the definition from the server, so moving through the tree never does (M3-5).
79. **For a new SSH host key, Cancel has the focus**, so that Enter trusts nobody (M3-5).
80. **`app` has a server in memory behind its `samples` feature**, since tests of `ui` may not reach `db` (ARC-1). It is not in the app that users get (M3-5).
81. **`sql_select_limit` is set before any statement when it must change**, also before a write. If it came between a write and `SELECT ROW_COUNT()`, that would answer about the wrong statement (RUN-2, M4-1).
82. **A successful statement stays successful if a cancel arrives as it ends**, since a write has then happened. If rows of a query were already thrown away, it counts as cancelled (M4-1).
83. **Work on a run that is dropped halfway closes the connection.** Nobody could say what the server still sends (M4-1).
84. **After a failed or cancelled statement the session sends one ping.** Its answer tells whether a transaction is still open, which an error does not (M4-1).
85. **Bytes are copied and exported as `0x…` in text formats** and as `X'…'` in `INSERT`. Text that is not valid UTF-8 is treated as bytes, so that nothing is replaced (M4-2).
86. **Sorting text ignores case**, then compares bytes. The server's collation is not known here. `NULL` sorts first, as in MySQL. Rows that arrive after sorting stand at the end until it is sorted again (M4-2).
87. **`INSERT` copies use the name `table_name`** if the columns come from no table or from several (M4-2).
88. **The tab-separated copy also writes an empty text as `""`** and `NULL` as nothing. A single cell is copied as it is, with `NULL` as that word (M4-2).
89. **No row limit is set for `SELECT … INTO` and `EXPLAIN`.** `sql_select_limit` would silently shorten the file that `INTO OUTFILE` writes, and change the plan. This was seen on 8.0, 8.4 and 9.7. `CALL` and other statements that are no queries are never cut, because stopping them could leave work half done (RUN-3, M4-3).
90. **The statement at the cursor is found by the service**, from the text that was sent. A cursor behind a statement on its last line belongs to that statement. On an empty line after the last finished statement nothing runs, so that nothing far away runs by surprise (M4-3).
91. **The gate looks at every statement before the first one runs.** It looks again when the session is open, and after any statement that changes how SQL is read, because `sql_mode` can turn a text into something else. If the rest no longer starts at the same place, the run stops (SEC-3, M4-3).
92. **An approval holds the exact text of a statement**, not a flag, so it can never cover another one (M4-3).
93. **After a lost connection, the next run may stop once.** If a transaction was open, or the session held variables, temporary tables or locks, the statement might have relied on them. The run then opens a new session, says what was lost and sends nothing. Otherwise it says so and runs (CON-9, RUN-7, M4-3).
94. **A session that rested for 5 seconds is pinged before use**, so that a loss is found before the statement is sent (M4-3).
95. **A tab changes its profile only without an open transaction.** The front end must ask and close the session first (M4-3).
96. **When all results reach 1 GB, the run waits for an answer.** Each yes allows 512 MB more. If the user takes longer than the server's `net_write_timeout`, usually 60 seconds, the server ends the connection (RES-2, M4-3).
97. **All messages of a run stand on one page**, beside the result tabs: affected counts, warnings and the error. A tab for each statement without rows would bury the results of a long file (M4-4).
98. **A run that sends nothing keeps the last results.** A refusal, a failed login or "no statement here" is told in the notice line. Only the first statement that is sent replaces them (M4-4).
99. **"Load All Rows" runs the exact text that gave the result**, even if the editor holds something else by now (M4-4).
100. **Closing a tab, changing its connection, disconnecting and quitting also ask while a statement runs**, not only about an open transaction, because a long `ALTER TABLE` is work too (M4-4).
101. **The row limit is chosen per window and starts at 500 each time.** An unlimited setting that survives a restart would surprise (M4-4).
102. **The grid keeps its own selection**, because the kit's table can select a cell or rows, but no block of cells. Cells are selected as one block (M4-4).
103. **Running statements connects a disconnected profile again**, since the tab's session needs it anyway (M4-4).

104. **Nothing is animated.** The limit is 120 ms, but the kit has one switch for all of its animation, and its scrollbars are slower than that (M5-1).
105. **When the focus disappears, the editor gets it.** Otherwise no shortcut would work until the next click (M5-1).
106. **After a lost connection, the message says that the statement may have taken effect.** The server may have finished it, and nobody can know (RUN-7, M5-1).

107. **The app's identifier is `app.raptor.Raptor`** (M5-3). Changing it after the first release would make macOS treat it as another app, so the owner should confirm it before.
108. **"Check for New Versions" exists only in a release**, which is told the page's address when it is built. The repository has no address yet, and a wrong link would be worse than none (M5-3).
109. **Third-party licenses are a text file inside the app**, made at build time from what each package brings along (M5-3).
110. **A release from CI is an artifact, not a published release.** Publishing is the owner's step (M5-3).

111. **There is a query history**, which the owner asked for on 25 Dec 2026. It is a file of its own, not a log, so SEC-2 still holds for logs. Each statement is added when it ends, by the window and by the command-line tool.
112. **Some statements are not in the history**: those that set the password of a database account (`StatementFacts::holds_password`), those longer than 256 KB, which are mostly values, and those on a profile that is not saved. At 16 MB the older half goes.
113. **A failed statement is kept with its error code only**, because the message may quote values.
114. **The history outlives its profile.** Deleting a profile keeps its statements, which then open on the connection of the tab in front. "Clear Query History…" deletes everything.
115. **The list shows the latest 5,000 statements and repeats in a row once.** The file has them all.
116. **⇧⌘C asks for a format, and ⌘C stays tab-separated without names**, so that pasting one value or a block never changes with an earlier choice. The format chosen last comes first until the app closes. This was also asked for by the owner.
117. **Only CSV and TSV can leave out the column names.** Markdown has no table without a header, and JSON and `INSERT` need them.
118. **JSON has numbers with every digit, and nested JSON as it is.** Programs that read numbers as floating point, such as JavaScript, may round large ones. A number that JSON does not allow, such as `007`, is text. A name that appears twice gets a number (`id`, `id_2`), so that no value is lost.
119. **The history measures only on this side**: the total time, the time until the first result, the time to read the rows, and the size of the values. Rows examined or index use would need more statements in the user's session, which could change what `SHOW WARNINGS` or `ROW_COUNT()` answer. The first time includes the network.

120. **PostgreSQL is added on the branch `postgres`**, which the owner asked for on 25 Dec 2026, from version 9.0 on. This changes the PRD's scope, which has MySQL only. `master` stays as it is for the two-week trial.
121. **PostgreSQL uses `postgres-protocol` and a small client of ours**, not `tokio-postgres`. That driver hides the column types of text results and whether a transaction is open. Both are needed.
122. **Rows of PostgreSQL are fetched in groups from a portal.** A result is cut by not asking for more. A cancel would work too, but it makes the user's open transaction fail.
123. **PostgreSQL before 9.3 cannot be reached with TLS.** Seen on 9.2: it shares no cipher with `rustls`, which has no weaker ones to turn on. The error says so and suggests SSH with TLS off.
124. **An object has a `variant` besides kind and name**: the argument types of a function, or the table of a trigger. PostgreSQL allows a name several times. It is empty for MySQL. The schema cache changed its format for it.
125. **The definition of a PostgreSQL table is put together here**, because the server has no statement for it. Its first line says so.
126. **The test lab builds PostgreSQL 9.0 from source**, checked against the published checksum. Docker cannot read its official image any more.

127. **One parser serves both dialects.** It lives in `crates/sql/src/query`, and a dialect says through a small trait how it differs. MySQL's completion cases passed unchanged after the move.
128. **A PostgreSQL function counts as a read only if it is on a list** taken from the servers' own catalogs, of functions that are never volatile. A function of the user's counts as a write, because the text does not show what it does. What a view, an operator or a cast calls cannot be seen either. So a read-only profile is read-only on the server too.
129. **Names without a schema are looked up in the current schema, `public` and `pg_catalog`.** If a document mentions `search_path`, nothing is underlined, because only the server knows where names lead.
130. **PostgreSQL uses the row limit of the portal**, so the server does not run such a query in parallel. A large aggregate can be slower than in `psql`. The other way would be a cancel, which entry 122 rules out.
131. **A pasted URI chooses the kind of database** by how it starts. The form also has a choice, and a field for the database, which PostgreSQL needs and MySQL does not.
132. **A known schema belongs to an engine and a database.** If a profile is changed to another one, the old schema is not shown, neither from memory nor from the cache on disk.

## Themes and fonts

133. **Sixteen well-known themes come with the app**, which the owner asked for. The editor's background and the hues of text are the originals'; some shades for hovering, selections and lines are ours. Where a color misses the 4.5:1 of the PRD, only its lightness differs; Solarized, Atom One Light and Catppuccin Latte differ most.
134. **The font list shows installed fixed-width fonts**, and the bundled one first. It asks Core Text (`core-text`, which `gpui` already uses) in the background. The interface keeps the system font.

## Favorite queries

135. **A query can be kept under a name and an alias**, which the owner asked for on 25 Dec 2026. Both are needed. The alias is one word, and no two favorites share one, so that what was typed always means one query.
136. **An alias is offered only where a statement begins**, not inside one, where it could push a column aside. After an empty line it is offered too, because people leave out the `;` there. Only the alias is matched, not the name.
137. **Favorites belong to no connection.** One list serves MySQL and PostgreSQL, so a query may be offered where it does not run.
138. **Favorites are in `config/favorites.toml`**, which can also be edited by hand. If it makes no sense it is never replaced, completion goes on without favorites, and the list says what is wrong. A change made by hand while the app runs counts once the list is opened.
139. **Choosing a favorite from the list opens it in a new tab**, like the history. Typing the alias is the way to insert one.

140. **The branch `postgres` went into `master`** on 25 Dec 2026, as the owner decided. This replaces the part of entry 120 that keeps `master` as it was for the two-week trial.

## License and identity

141. **The license is PolyForm Internal Use 1.0.0, with a permission for personal use added** (owner, 25 Dec 2026). People may use Raptor and change it for themselves, but not sell or distribute it. This is not open source, which replaces that decision in the PRD. Pull requests wait for a contributor agreement.
142. **Commits carry GitHub's no-reply address** (owner, 25 Dec 2026). The history was rewritten once for this, before the repository was public, so older commit ids no longer exist.
143. **Raptor is free for noncommercial use and paid for work** (owner, 26 Dec 2026), because it is meant to earn money. The license is PolyForm Strict 1.0.0, with a permission for one's own changes added. This replaces the license of entry 141, under which companies could use it for free. The rest of that entry stands. The owner, who holds the rights, needs no license.

## Releases

144. **Until there is an Apple Developer membership, a tag builds a disk image that is not notarized** (owner, 26 Dec 2026). It is signed ad hoc and goes into a draft release, which the owner publishes by hand. macOS blocks its first start until the user allows it. This is an exception to SEC-5 in the TRD for the time being: the M5 gate stays open, and tags are signed as soon as the secrets named in `.github/workflows/release.yml` exist.

## Phase 2

145. **Phase 2 is planned and approved, and is built now** (owner, 26 Dec 2026): `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`. It takes in much of what version 1 left out, and new ideas such as query parameters and explain.
146. **There is no trial period** (owner, 26 Dec 2026). People may use the app as much as they want. This drops the two weeks of daily use as the success test of version 1, and nothing waits for them, including MCP. The threat review before MCP stays.
147. **In phase 2, a milestone waits only for what its tasks name.** The open items of the M5 gate do not hold it up, because they need an Apple membership and a quiet Mac.
148. **No MySQL before 8.0, no Linux, no Windows and no plugins** (owner, 26 Dec 2026).
149. **AI features use Claude, with the user's own account** (owner, 26 Dec 2026).
150. **That works through the Claude Code installed on the Mac, or with an API key.** The owner asked for a login as in VS Code, but that extension is Anthropic's own, and Anthropic does not let other apps offer a Claude.ai login. Users may sign in to the unmodified Claude Code themselves. Ask Anthropic to confirm our use before release (TRD for phase 2, M13).
151. **Each shared contract of phase 2 comes with the task that uses it**, as its first commit, and not all of them at the start of a milestone. The tasks are done one after another, so commands that nothing answers yet would help nobody. This replaces the order in "Changes to shared contracts" of the TRD for phase 2.
152. **A new favorite is for the kind of database of its tab**, and for all of them if the tab has no connection. A tab without a connection is offered every favorite, because its kind is not known. This replaces entry 137.

### Parameters

153. **Some things that look like a placeholder are none.** `:name` must not touch a name, a quote, a closing bracket or a dot before it. In an executable comment, a `PREPARE`, an `EXPLAIN` with `GENERIC_PLAN`, and a statement that creates or alters a routine, trigger or event, nothing is replaced. If the server then does not understand the text, it says so.
154. **Each `?` has a value of its own**, called `?1`, `?2` and so on, counted through everything that runs. `:name` and `$1` have one value for each name in a run.
155. **A value is checked by reading the filled statement again.** Anything but one literal for each placeholder is refused, also in a release build. A number has digits, a sign, a point and an exponent: older servers read `0x1F` or `1_000` as a number and an alias. A text next to another text is refused, because servers join them. A zero byte is refused where it cannot be escaped: in PostgreSQL, and in MySQL with `NO_BACKSLASH_ESCAPES`.
156. **Values are asked for before anything else is judged**, also on a read-only profile, because the gate judges only filled text. The question about a missing `WHERE` then brings the filled statement along, and that is what an approval holds.
157. **If a statement changes how SQL is read, and the rest has placeholders at other places than before, the run stops** (entry 91). A value belongs to the place that the user saw.
158. **"Load All Rows" repeats the statement with its values** and does not ask again (entry 99).
159. **The command-line tool takes values as arguments and never asks for them.** Its help says that others can see arguments, and that the history keeps the filled statement, so that nobody passes a secret.
160. **After `<`, `>`, `<=` and `>=`, the compared column is known too**, for the type that the form suggests. So completion offers the values of an `ENUM` there as well, as it did after `=`.

### Explain

161. **Explain refuses a statement whose text calls a function that is not known to only read**, or that assigns a variable, on every profile. Servers run some of these while they plan. This was seen on MySQL 8.0, 8.4 and 9.7 and on PostgreSQL 9.0, 9.6, 14 and 18. Explain and Run is still there for them.
162. **The server itself also keeps a plan from writing**, because the text does not show what a view calls. A plan of `SELECT … WHERE id = (SELECT … FROM a_view)` ran a function that inserted a row. So PostgreSQL plans in a transaction that only reads, or behind a savepoint in the user's transaction. MySQL gets `SET TRANSACTION READ ONLY` for the plan of a read. `START TRANSACTION` would end the user's `LOCK TABLES`.
163. **MySQL shows no plan of a write that names a view, nor of anything that names a view while a transaction is open.** The protection of entry 162 cannot be had there: MySQL refuses to plan a write in a transaction that only reads, and cannot change an open one. Raptor says so. It looks the names up in `information_schema`, in any schema that the statement names.
164. **An `EXPLAIN` that the user has written is replaced by ours**, with its options, in Explain and in Explain and Run. So `EXPLAIN ANALYZE DELETE …` does not run with Explain. Only `GENERIC_PLAN` is kept, because without it the parameters would have no value. What is not certain, such as an executable comment that this server may or may not read, is refused.
165. **Explain and Run of a write is refused on MySQL.** `EXPLAIN ANALYZE` does not run an `INSERT`, `REPLACE` or a write to one table, and shows nothing for it. For an `UPDATE` with a join it showed times and changed nothing. Its name would not be true.
166. **MySQL's measured plans are read from text, and the others from JSON.** 8.0 and 8.4 measure only as text (8.4 needs a setting for JSON). For the plan of a write, Raptor asks servers since 8.3 for the older JSON and puts the setting back, because the newer one says only `<not executable by iterator executor>` for an `UPDATE` or `DELETE`.
167. **The most expensive step is the one with the largest share of its own**: its time in all loops, or its cost, without the steps below. With one step nothing is marked. A full scan is marked only for a table, not for a result inside the statement.
168. **A plan is for one statement.** With several selected, Raptor asks for one.

### Find and filter

169. **A row is named by its number as the server sent it.** Reading a value takes that number, and only a `View` turns a position into one. A view never moves a row; sorting and filtering make a new view with a new number. The window draws, selects and copies from the view that it holds. If the service has another one by the time a copy or export begins, that fails with a sentence instead of taking other rows.
170. **Cells that match are kept as one bit each.** So counting, marking and going to the next match read no values, sorting does not change them, and 100,000 rows of 12 columns take about 0.2 MB.
171. **The last wish counts, in the order in which the user had it.** `submit` notes the order and filter that are wanted and stops the job before it. The last job does the work of both. A search is separate and stops only an earlier search.
172. **There is one filter at a time**, by the text of the search or by a value. A search inside a filter by a value counts and visits only the rows that are shown.
173. **A search looks at the text of a value, or at `0x` and its hex digits for bytes.** The size that the grid writes behind bytes is not searched, nor are signs such as `␊`. Text that is not valid UTF-8 is found by its hex digits and by its ASCII letters. Case is ignored letter by letter, so `ß` does not find `SS`, and the Greek `ς` is the same as `σ`.
174. **With another filter, the user stays at the same cell if it is still shown, and a larger selection ends.** In another order, the selection stays at its place on the screen, as before.
175. **Closing the search also ends the filter**, so that no rows stay hidden without a sign of it. Escape in the grid does that before it leads to the editor. Cmd+G and Cmd+Shift+G go to the next and previous match from anywhere, because only the results use them.
176. **The command-line tool has no search in results** (CTR-3). It writes everything to the standard output, where other tools search.
177. **Go to definition says nothing unless one thing is certain** (DEF-2). It answers only if the parser understood the whole statement, and if it knows the columns of every table that a name could belong to. A name that two tables have gives nothing, also after `USING`, where both mean it. A name in the select list and the same name in a table are two things, unless both are the same column.
178. **The definition of a column of a CTE or a derived table is the entry of its select list**, or the name in a list such as `x (a, b)`. If a `*` brought it along, it is the column of the table. On the name itself, where it is introduced, the cursor goes to its start.
179. **What else can change the meaning of a name counts, too.** A table that the file creates as temporary has no definition. Without a schema, a table has none below a `USE` of another schema, and in a file that sets `search_path`: nobody knows whether the user has run that. In a stored program, a column without a table in front of it may be a variable. In PostgreSQL, a table outside the current schema is found only in `public` and `pg_catalog`, and only if no other schema has its name.
180. **Cmd+click works when the button is up again**, with the position that the kit gives for the mouse (DEF-3). The kit also has a provider for definitions that underlines names under the mouse. It is not used: it would ask the engine at every move, and it says nothing about a name that is not known.
181. **An answer that comes late is dropped**, if the text, the cursor or the tab has changed or something else is open.
182. **The command-line tool has `define`** (CTR-3), with the options of `complete`.
183. **Explain asks before a statement that calls functions which Raptor does not know, instead of refusing it** (owner, 26 Dec 2026). The owner's words: "a dialog box explaining the situation would be great. then user is allowed to choose whether he still wants to run it." This replaces entry 161 for such functions. Cancel is the default, nothing is sent before the answer, and a yes holds one exact text with its values, for one plain Explain. The command-line tool asks for `yes`.
184. **Where the server cannot be kept from writing, Explain still refuses.** The owner has not spelled this out; it is how entry 183 was read. It concerns, on MySQL, the plan of a write and everything in an open transaction (entry 163). A read-only profile refuses too (EXP-4), and so does every profile for a variable assignment and for a function that is known to write, such as `nextval`.
185. **Plain Explain on MySQL may change a temporary table, if a view hides a function that writes to it** (owner, 26 Dec 2026). The owner accepts this limit, and the README names it. Other tables stay protected (entries 162 and 163). This closes the M6 gate.

### Column origins

186. **MySQL's word for the origin of a column is checked against the statement.** For a column of a derived table or a CTE, 8.0, 8.4 and 9.7 send the real table but the column's name inside the query. `SELECT x.id FROM (SELECT customer_id AS id FROM orders) x` claims to show `orders.id`. So a name counts only if the parser understands the whole statement and the alias stands for the table itself (`Language::row_source`, ORG-3). Columns through a CTE or a derived table have no origin on MySQL.
187. **Before an origin is used, MySQL is asked whether the table is a temporary one** (`SHOW CREATE TABLE`), in the session of the tab. The protocol sends the same for a temporary table and for the one that it hides. If the server does not answer, there is no origin.
188. **Columns of one table may show different rows of it**, as in a join with itself. PostgreSQL does not say so. Where several columns must belong to one row, the statement must read the table only once.

### Export and pins

189. **A result knows its statement and how its server reads SQL.** So `INSERT` statements quote names, texts and bytes for the server that the rows are from. Before, they were always written for MySQL, also for rows from PostgreSQL.
190. **"Export As…" replaces "Export as CSV…"**, and asks for the format first, like "Copy As…". The format chosen last comes first, and copying and exporting each remember their own.
191. **Pins stand before the results of the last run**, and their tabs show the time of their run. A result that is no longer pinned stays until the next run, so unpinning never makes something vanish.
192. **The command-line tool prints rows in every format** (`run --format`, `--no-names`). It has no pins, because it prints a result and forgets it (CTR-3).
193. **`jiff` tells the time on a clock.** It is the version that `gpui-kit` already uses, so no crate is new.

### Following a key

194. **One command follows a key.** `FollowKey` reads at once if one key fits, and answers with a list if there are several. So the user is asked only when there is something to choose, and nothing is read before.
195. **The value is compared exactly or not at all.** Floating-point and JSON values are refused, because the server shows less than it compares. All others are written as literals of the server that the rows are from.
196. **A result can outlive its session.** If that session held nothing, such as a temporary table, a new one of the same profile serves as well. If it did, or if the profile leads to another server by now, the key is not followed.
197. **Following a key works inside a savepoint on PostgreSQL**, if a transaction is open. A click must not cost the user their uncommitted changes. MySQL needs none: an error in a query does not end a transaction there.
198. **What a key brings counts as part of the last run.** The next run replaces it, unless it is pinned. The keyboard goes to the new rows, so that one can go on from there.
199. **The command-line tool follows no keys**, because it keeps no results to start from (CTR-3).

### Builds of branches

200. **A disk image is named after its tag or branch** (owner, 27 Dec 2026), so that builds can be told apart. The branch `version-2.0` gives `raptor-v2.0.dmg`, and so does the artifact on GitHub. The version inside the app still comes from `Cargo.toml`.
201. **The app's version is 2.0.0** (owner, 27 Dec 2026), to go with the branch `version-2.0`. A tag for it has to be `v2.0.0`.

### A review of the whole code

These entries record what the fixes of a code review chose (27 Dec 2026).

202. **On PostgreSQL, a name before parentheses counts as an alias only where one can stand**: after something in a `FROM`, or in the list of a `WITH`. Everywhere else it is a call, and an unknown function is no read. Before, `DISTINCT ON (a) f(a)` and `FROM t, f(1) AS (a int)` passed on a read-only profile.
203. **MySQL's warnings are not read if the next statement asks for `ROW_COUNT()`.** This completes entry 81: `SHOW WARNINGS` makes it answer -1, and no other way to read them was found. The messages say how many there are. "Next" is the one that follows in the tab, even if it runs later by itself. A `ROW_COUNT()` that is only typed afterwards still answers -1 after a write with warnings.
204. **A result remembers the schema that it ran in.** Load All Rows, Open Statement and following a key use that one, not the schema that the tab had when the script began. The session goes there for that run, and the tab keeps its own schema for the next one.
205. **A session that has lost its schema leaves the tab without one**, so nothing is switched before the next statement. In a transaction that has failed, a picked schema waits until the user has ended it.
206. **A cancel that could not be sent can be repeated.** Only when the server was asked and goes on does another cancel lead straight to closing the connection (RUN-6).
207. **Changing a setting in the window writes only that setting**, into the file as it is now. What was edited by hand meanwhile stays, and takes effect at the next start.
208. **A time zone such as `+01:00` means east of Greenwich on both databases.** PostgreSQL gets it as an interval, because it would read a name like that as west.

## Open for the owner

- Anthropic's answer on running the user's Claude Code from Raptor, before M13 is released.
- How a paid license is sold, its terms and its price. A lawyer should read both licenses first.
- Whether the owner's employer has a claim to side projects. Settle it in writing before selling.
- Trademark check of the name, before release.
- Apple Developer membership, needed for `M5-3`.
