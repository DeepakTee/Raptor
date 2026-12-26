# TRD: Raptor, a native SQL client in Rust

> Written for MySQL alone. PostgreSQL was added on 25 December 2026 (`DECISIONS.md` entries 120 to 132). Requirements that name MySQL or its driver hold for MySQL; the section PostgreSQL says what differs. For the current state, see the [overview](README.md).

Dec 24, 2026 · @Deepak

This document turns the [PRD](https://claude.ai/artifact/AkMLi4ynSQb4cZfpdzoZPL) into build requirements. The PRD has been updated to match the findings below.

## Architecture review

The PRD is sound to build now that 13 findings have a resolution. The most serious was that SSH tunnels would have silently lost TLS and could have exposed the database password.

The library findings come from reading the published source of the pinned versions. Nothing has been run on a Mac yet.

| # | Severity | Problem in the original PRD | Resolution here |
| --- | --- | --- | --- |
| 1 | Blocker | It prefers a Unix socket for the SSH tunnel’s local end. `mysql_async` 0.37.1 skips TLS on Unix sockets without an error. It also treats them as safe for sending the password in clear text. | Never use a Unix socket for a tunnel. Use one loopback port that stays open while the tunnel is in use (CON-3). |
| 2 | High | A 256 MB cap says “stop reading”. The driver reads the rest of an abandoned result before the session can be used again. | Cancel the query on the server, then drain (RUN-5). |
| 3 | High | Autosave runs 500 ms after typing stops, yet a force-quit may lose at most 1 second. Continuous typing never triggers the save. | Add a 1-second maximum wait (FIL-1). |
| 4 | High | It runs all tests in CI on Apple silicon and tests against containers. GitHub’s hosted Apple silicon runners [do not support nested virtualization](https://docs.github.com/actions/reference/github-hosted-runners-reference), so Docker cannot run there. | Run database tests on the owner’s own Mac and the rest on hosted machines (Testing). |
| 5 | High | MCP has no place to attach, and the PRD bars interfaces that version 1 does not use. | Make `app` a UI-free service that the window and command-line tool both use from version 1 (Architecture). |
| 6 | High | Read-only mode relies on a session setting that [any session can switch back](https://dev.mysql.com/doc/refman/8.4/en/set-transaction.html). | Add a statement check that also blocks changes to that setting (SEC-3). |
| 7 | Medium | A 500-row limit cannot tell exactly 500 rows from a cut-off result. | Ask for one extra row and hide it (RUN-3). |
| 8 | Medium | A late `KILL QUERY` could hit the next statement in the same session. | Hold the next statement until the cancel settles (RUN-4). |
| 9 | Medium | The 16 ms key-to-screen target leaves no slack on a 60 Hz display, where one refresh alone takes 16.7 ms. | Measure key press to frame submitted, at 8 ms (Performance). |
| 10 | Medium | It tests MySQL 8.0 and 8.4 only. MySQL 8.0 [reached end of life in April 2026](https://docs.oracle.com/iaas/releasenotes/mysql-database/heatwave-970-849-8046.htm), and 9.7 is the newer long-term release. | Keep 8.0 support and add 9.7 to the tests. |
| 11 | Medium | Tab must accept a completion. In `gpui-kit` 1.1.0 it indents instead; the [fix](https://github.com/longbridge/gpui-kit/commit/583d0e22bb34e6f215dc55a0c04407766da0ef38) was merged after that release. | Bind Tab in our code, and prove it in Milestone 0 (UI-3). |
| 12 | Medium | Failing the build on a 20% slowdown will misfire, because shared CI machines vary in speed. | Gate on instruction counts, not time (Performance). |
| 13 | Medium | Writing a temporary file and renaming it replaces symbolic links and drops file permissions. | Resolve the link first and copy the metadata (FIL-3). |

## System architecture

The six PRD crates stay. The main change is that `app` becomes a service with no UI dependency, so a new front end can attach without touching the core.

*Diagram: MCP later plugs in beside the window, behind the same policy gate (crates, their dependencies and the future MCP adapter)*

ui · Window, editor, tree, grid · gpui-kit, main thread only\
Command-line tool · Milestones 1 and 2 checks · Proves app needs no window\
mcp (after version 1) · Tools for AI clients · New crate, off by default\
app: the service layer, with no UI dependency · Policy gate: who is asking, which profile, what the statement does · Tab and session state, background jobs, stale-result checks · Commands in, events out\
sql · Lexer, split, scope, · completion, · statement kind\
catalog · Immutable schema · snapshot and indexes\
db · Sessions, cancel, SSH, · introspection · Tokio lives here\
store · Files, profiles, cache, · Keychain\
MySQL server\
Disk and Keychain

- **ARC-1:** Dependencies run one way: `ui` → `app` → `sql`, `catalog`, `db`, `store`. `sql`, `db` and `store` may use `catalog`. No other links are allowed.
- **ARC-2:** `app` must not depend on `gpui`. CI fails if it does, or if `sql` or `catalog` pull in Tokio, `gpui` or `mysql_async`.
- **ARC-3:** Every action goes through one `app` command, whoever asks. No front end may call `db` or `store` directly.
- **ARC-4:** Driver types, error codes and catalog queries stay in the module of their engine in `db` and `sql`: `mysql` or `postgres`.
- **ARC-5:** The command-line tool uses the same `app` service as the window. That gives the service a second real user in version 1, which satisfies the PRD’s rule against unused interfaces.

### Pinned stack

| Need | Crate and version | Condition |
| --- | --- | --- |
| UI | `gpui-kit` 1.1.0 | It pins `gpui` exactly to 0.3.0, so upgrade the two together. |
| MySQL | `mysql_async` 0.37.1 | Use the `rustls` backend and turn the default features off. |
| PostgreSQL | `postgres-protocol` 0.6.13 | Only the messages. The client around it is ours (`DECISIONS.md` entry 121). |
| SSH | `russh` 0.67.1 | Known-hosts checks and an agent client are built in. |
| Passwords | `keyring` 4.2.0 | Use the stable 4.x line, not the 5.0 alpha. |
| Time on a clock | `jiff` 1.1.1 | The one that `gpui-kit` brings along. Upgrade it together with the kit. |

These four plus `rmcp` 3.17.0, a Rust MCP library, resolve to about 575 crates for Apple silicon. None declares a GPL license. Three use MPL-2.0, which the approved list must allow explicitly. The highest Rust version any of them declares is 1.91.

## Core contracts

Four interfaces carry the design. Signatures are a starting point; the ownership and rules around them are the requirement.

```rust
// app: the only entry point for every front end
pub enum Actor { User, Cli }            // an Agent variant arrives with MCP

pub struct Request {
    pub actor: Actor,
    pub command: Command,               // RunStatement, Cancel, Describe, Complete, ...
    pub limits: Limits,                 // rows, bytes, time
}

pub trait Service: Send + Sync {
    fn submit(&self, req: Request) -> JobId;
    fn events(&self) -> EventStream;    // every event carries its JobId
}

// db: engine-neutral
#[async_trait]
pub trait Engine: Send + Sync {
    fn capabilities(&self) -> &Capabilities;
    async fn connect(&self, spec: &ConnectSpec, route: Route)
        -> Result<Box<dyn Session>, DbError>;
    fn explain(&self, stmt: &str, measured: bool, generic: bool) -> Option<String>;
    fn read_plan(&self, answer: &str) -> Option<Plan>;   // None: show the text
}

#[async_trait]
pub trait Session: Send {
    fn canceller(&self) -> Arc<dyn Canceller>;   // usable while run() is busy
    async fn run(&mut self, stmt: Statement, limits: Limits, out: ResultSink)
        -> Result<RunSummary, DbError>;
    async fn plan(&mut self, stmt: Statement, guard: PlanGuard, limits: Limits, out: ResultSink)
        -> Result<RunSummary, DbError>;          // like run(), but the server cannot write
    async fn introspect(&mut self, step: Step, scope: Scope)
        -> Result<CatalogDelta, DbError>;
}

#[async_trait]
pub trait Transport: Send + Sync {
    async fn open(&self, target: &HostPort) -> Result<Route, TransportError>;
}

// sql: pure functions, no I/O
pub trait Language: Send + Sync {
    fn split(&self, text: &str) -> Vec<StatementSpan>;
    fn classify(&self, stmt: &str) -> StatementKind;   // Read, Write, Ddl, Session, Unknown
    fn placeholders(&self, stmt: &str) -> Vec<Placeholder>;
    fn fill(&self, stmt: &str, values: &[Literal])     // one literal for each placeholder
        -> Result<Filled, (usize, ValueProblem)>;
    fn explainable(&self, stmt: &str) -> Result<Explainable, NoPlan>;
    fn complete(&self, req: &CompletionRequest, cat: &CatalogSnapshot) -> CompletionList;
    fn define(&self, text: &str, cursor: usize, schema: Option<&str>, cat: &CatalogSnapshot)
        -> Option<Definition>;                     // a place in the text or an object
    fn quote_name(&self, name: &str) -> String;
}
```

- **API-1:** `Route` carries both the address to dial and the real host name to verify. TLS code must read the second.
- **API-2:** `StatementKind::Unknown` counts as a write wherever safety depends on it.
- **API-3:** Errors are typed by stage: SSH reach, SSH login, database reach, MySQL login, statement. The server’s code and text travel with them.
- **API-4:** Requests and events are plain data that can be serialized. Exact numbers travel as text, never as floating point.
- **API-5:** Results are addressed by an explicit handle, not by “the current tab”.

## Concurrency

Three execution areas keep the window responsive, and only messages cross between them.

| Area | Runs | Must never |
| --- | --- | --- |
| Main thread | Drawing, input, applying events | Block, parse SQL, touch disk or network |
| Background pool | Completion, statement splitting, sorting, export | Hold a lock the main thread needs |
| Tokio runtime, 2 worker threads | MySQL, SSH, introspection | Call `gpui` |

- **CNC-1:** The catalog is an `Arc` snapshot behind an atomic swap. Readers take a copy of the pointer and never wait.
- **CNC-2:** Every completion request carries the document version and catalog version. A result is dropped if the document has changed.
- **CNC-3:** A newer completion request cancels the older one. The engine checks for cancellation at each parser stage.
- **CNC-4:** Row batches use a bounded channel. When the grid falls behind, reading from the server slows down instead of memory growing.
- **CNC-5:** Events are applied at most once per frame, however many batches arrive.
- **CNC-6:** A panic in a background job becomes an error event for that job. It must not close the app or lose text.

## Connections, TLS and SSH

An encrypted, verified connection is the default for remote hosts, and it stays verified through a tunnel.

- **CON-1:** Use `rustls`. A profile set to verify must fail to connect if TLS is not active. Check this after the handshake; do not assume it.
- **CON-2:** Through a tunnel, set the driver’s TLS host name override to the real database host.
- **CON-3:** For each profile with a tunnel, bind one random port on `127.0.0.1` and keep it open until the last session closes. Forward each connection over its own channel in the shared SSH connection.
- **CON-4:** Accepted risk: while the tunnel is open, any program on the Mac can reach the database port, though it still needs a login. Never bind to another interface, never save the port, and close it on sleep, quit or SSH failure.
- **CON-5:** Check SSH host keys before any login attempt. Refuse a changed key with no option to continue from that dialog.
- **CON-6:** Read the connection id with `SELECT CONNECTION_ID()` after login and use it for cancelling. A proxy may report a different id at the handshake.
- **CON-7:** Never register a handler for `LOCAL INFILE`. The driver always announces support for it, and a hostile server could otherwise request local files.
- **CON-8:** Send one statement per call. The driver always enables multi-statements, so a splitting mistake could otherwise run a hidden second one.
- **CON-9:** After a lost connection, tell the user that temporary tables, session variables and any open transaction are gone.

A profile uses one session per tab that has run something, one for introspection, and one briefly while cancelling. Close idle tab sessions after 30 minutes unless a transaction is open or temporary tables may exist. This protects servers with low connection limits.

### JDBC `sslMode` mapping

| URI value | Profile mode |
| --- | --- |
| `VERIFY_IDENTITY` | Required with verification |
| `VERIFY_CA` | Required with verification, with a notice that the host name is now checked too |
| `REQUIRED`, `PREFERRED` | Required without verification, with a notice |
| `DISABLED` | Off, with a warning for remote hosts |

## PostgreSQL

It meets the same contracts as MySQL: `Engine`, `Session` and `Canceller` in `db`, and `Language` in `sql`. The numbers are entries in `DECISIONS.md`.

| Topic | What differs |
| --- | --- |
| Driver | A small client of ours on `postgres-protocol`, because `tokio-postgres` hides column types and the state of the transaction (121) |
| Row limit | Rows come in groups from a portal, and a result is cut by not asking for more, not by a cancel, which would fail the open transaction (122, 130) |
| TLS | Not possible before 9.3 (123) |
| Objects | Names can repeat, so an object also has a `variant` (124). The definition of a table is put together here (125) |
| Parsing | One parser in `sql/src/query` serves both dialects (127) |
| Reads and writes | A function counts as a read only if it is on a list of those that never change data (128) |
| Finding names | The current schema, `public` and `pg_catalog`. Nothing is underlined once a document mentions `search_path` (129) |
| Which database | A URI or the form decides, and a known schema belongs to an engine and a database (131, 132) |

## Catalog and introspection

The catalog is a compact, read-only structure that a background job rebuilds and swaps in whole.

- **CAT-1:** Store names once and refer to them by number. Objects sit in flat arrays, not nested maps. This is what makes 100,000 columns fit the memory target.
- **CAT-2:** Keep three indexes: exact name, sorted name for prefixes, and word starts (`cid` finds `customer_id`).
- **CAT-3:** Split the snapshot by schema. Refreshing one schema replaces that part and shares the rest.
- **CAT-4:** Record each schema’s load stage: names, structure or source. Error underlining and completion both read it.
- **CAT-5:** Record `lower_case_table_names`, `sql_mode` and the server version. Name comparison follows the server, not macOS.
- **CAT-6:** Extra details are a string map per object, so an unknown detail can still be shown.
- **CAT-7:** Introspection runs stage 1 for all schemas, then stage 2 one schema at a time. The schema a tab needs jumps the queue.
- **CAT-8:** If a refresh fails partway through a schema, discard that schema’s partial result.

The disk cache is one binary file per profile with a format version and a checksum. If either does not match, delete it and introspect again. A bad cache must never stop the app from opening.

## Completion engine

Completion is a pure function: text, cursor and catalog snapshot in, ranked list out. Every step below can be tested without a window or a server.

1. **Split** the document into statements and find the one under the cursor. Only the edited statement is processed again.
2. **Lex** it into tokens that keep their exact position, including unfinished strings and comments.
3. **Parse with recovery.** On an unexpected token, record a gap and resume at the next clause keyword.
4. **Resolve scope**: tables, aliases, CTEs, derived tables and outer queries at the cursor.
5. **Work out what fits** at the cursor, such as a table name, a column or an `ON` condition.
6. **Collect and rank** candidates in the PRD’s order, then cut to 200.

- **CMP-1:** Same input, same output. Recently accepted items are passed in as data, not read from disk.
- **CMP-2:** Limit nesting to 128 levels and a single statement to 1 MB. Past either, offer keywords only.
- **CMP-3:** The parser must not recurse without a limit. A deep query must not overflow the stack.
- **CMP-4:** The PRD’s cases become a table-driven test file that a non-programmer can extend.
- **CMP-5:** `DELIMITER` is handled by the splitter and never sent to the server.
- **CMP-6:** Use the `sql` lexer for highlighting if the editor accepts outside tokens. Otherwise use the kit’s SQL grammar and accept small differences in color only.
- **CMP-7:** Where MySQL versions differ, such as in reserved words, use the connected server’s version.

## Query execution and results

Each session runs one statement at a time and moves through fixed states: idle, running, cancelling, draining, then idle or lost.

- **RUN-1:** Before running, `app` checks the profile, the statement kind and whether a write lacks `WHERE` and `LIMIT`.
- **RUN-1a:** Values for placeholders are put into the text first, and these checks see the filled text. An approval holds that text. Details: PAR-1 to PAR-9 in the [TRD for phase 2](TRD-phase-2.md).
- **RUN-1b:** A plan is a request of its own. Without measuring, nothing of the statement may run. Details: EXP-1 to EXP-6 in the [TRD for phase 2](TRD-phase-2.md).
- **RUN-2:** Set `sql_select_limit` only when its value must change, to avoid an extra round trip on every run. Send nothing between a statement and a `ROW_COUNT()` that follows it (`DECISIONS.md` entries 81 and 203).
- **RUN-3:** For a limit of 500, request 501 rows. If the extra row arrives, hide it and mark the result as limited.
- **RUN-4:** A cancel names the run it is for and does nothing if that run has ended. The session accepts no new statement until the cancel returns and the connection answers a ping.
- **RUN-5:** At the memory cap, send `KILL QUERY`, then drain. Do not simply drop the result.
- **RUN-6:** If a cancel has not taken effect within 5 seconds, offer to close the connection. MySQL [checks for a kill only at intervals](https://dev.mysql.com/doc/refman/8.4/en/kill.html), so some statements stop late. If the request itself failed, the next cancel sends another one.
- **RUN-7:** Never re-run a statement automatically, including after a cancel or a reconnect.

### Result storage

- **RES-1:** Keep rows in column blocks of 1,024 rows, holding the server’s bytes. Format a value only when it is drawn, copied or exported.
- **RES-2:** The 256 MB cap counts stored bytes plus index overhead, per result. Add a 1 GB cap across all open results, freeing nothing without asking.
- **RES-3:** `NULL` has its own flag and is never an empty string.
- **RES-4:** Export writes the loaded rows and says so when the result is limited. CSV writes `NULL` as an empty field and an empty string as `""`.
- **RES-5:** Sorting builds a row order in the background; it does not move the data.
- **RES-6:** A row is named by its number as the server sent it, which never changes. A position on the screen means something only together with its `View`, the order and filter of one moment. Commands with positions carry the view's number and are refused if there is another view by now (`DECISIONS.md` entry 169). What rows are found is in the [TRD for phase 2](TRD-phase-2.md), FND-1 to FND-5.

## Files and persistence

User text outranks everything else, so each write path has a defined worst case.

- **FIL-1:** Autosave a scratch tab 500 ms after typing stops, and at least once every second during continuous typing. Unsaved changes to saved files use the same timing for their backup.
- **FIL-2:** On Save, flush the data to disk before the rename. Autosave may skip the flush: it covers an app crash, not a power cut.
- **FIL-3:** Before replacing a file, resolve symbolic links and copy permissions and extended attributes. If the folder is not writable, ask before writing in place.
- **FIL-4:** Keep a file’s line endings and byte-order mark. If it is not valid UTF-8, open it read-only and offer to convert a copy.
- **FIL-5:** Detect outside changes by comparing content, not only the modified time.
- **FIL-6:** Only one copy of the app may own the data folder. A second launch brings the first to the front.

| Data | Format | Contains |
| --- | --- | --- |
| Profiles | TOML, versioned | Everything but secrets |
| Session state | JSON, versioned, previous copy kept | Tabs, cursors, connection per tab |
| Catalog cache | Binary, versioned, checksummed | Schema names and comments |
| Recently accepted completions | JSON per profile | Object names only |
| Query history | JSON lines, at most 16 MB | Statements, profile names, schemas, outcomes; no values from results, no error messages |
| Favorite queries | TOML, versioned | Names, aliases, statements and the kind of database |
| Secrets | macOS Keychain | Database and SSH passwords, key passphrases |

Files in the app folders are readable by the owner only.

## UI layer

The UI draws state and sends commands. It holds no business rules.

- **UI-1:** Wrap `gpui-kit`’s editor and table behind two small modules of our own. No other UI file may import those kit types. This limits the damage if a component must be replaced.
- **UI-2:** Supply completion through the kit’s `CompletionProvider`. It already covers both the popup and inline text.
- **UI-3:** Tab must accept the popup item first, then inline text, then indent. Version 1.1.0 needs our own key binding for the first step.
- **UI-4:** Set the inline-text delay ourselves. The kit’s default is 300 ms, which will feel slow for a local rule.
- **UI-5:** Confirm in Milestone 0 that the popup keeps our ranking and can update without moving the selection. If it sorts again itself, draw our own popup.
- **UI-6:** Every color comes from the theme file. A CI search rejects color literals in `ui`.
- **UI-7:** Each action has one entry holding its name, shortcut and command. The menu bar, palette and right-click menus all read it.

## Future MCP support

MCP (Model Context Protocol) will let an AI client use this app’s schema knowledge and saved connections without ever receiving a password. Version 1 ships no MCP code, only the structure that lets it be added as one new crate.

The app acts as an MCP server only. Using outside MCP servers from inside the app is out of scope.

### What version 1 must have ready

- **MCP-1:** `app` runs without a window (ARC-2, ARC-3).
- **MCP-2:** Every request names its actor, and one policy gate decides whether it may run.
- **MCP-3:** Row, byte and time limits are part of each request, not global settings.
- **MCP-4:** Results have explicit handles. The [current MCP revision, 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/server/tools), has no protocol-level session, so state must be named in each call.
- **MCP-5:** Profile files keep fields they do not recognize, so a later `mcp` section survives older versions.
- **MCP-6:** No `mcp` crate, setting, menu item or dependency ships in version 1. Record the feature in `LATER.md`.

### Planned design

1. The AI client starts a small helper, `raptor mcp`, and talks to it over standard input and output.
2. The helper passes messages to the running app through a Unix socket that only the same user can open.
3. The app applies the policy gate and asks the user for approval where the rules require it.
4. A statement runs in its own read-only session, never in a user’s tab.
5. The app returns capped rows, or a handle for fetching more.

The helper holds no credentials. If the app is closed, the helper says so and does nothing. There is no network listener, which avoids the login system an HTTP server would need.

### Planned tools

| Tool | Returns | Approval |
| --- | --- | --- |
| `list_profiles` | Names of profiles opened to MCP, without hosts or users | None |
| `search_schema`, `describe_table` | Names, columns, keys and comments from the catalog | None |
| `check_sql` | Unknown names and statement kind, without running it | None |
| `explain_query` | The plan, never `EXPLAIN ANALYZE`, which runs the query | None |
| `run_read_query` | Up to 100 rows by default, and a handle | Each time, or per session if the user allows it |
| `propose_sql` | Opens the text in a new tab for the user to review and run | The user runs it |

There is deliberately no write tool. `propose_sql` keeps a person’s hand on every change.

### Safety rules

- **MCP-7:** MCP is off by default, and turned on per profile. The connection form recommends a restricted, read-only MySQL user for it.
- **MCP-8:** Allow a single `SELECT`, `SHOW` or plain `EXPLAIN`. Refuse everything else, including `INTO OUTFILE`, locking reads, variable assignment and `Unknown` statements.
- **MCP-9:** Run inside `START TRANSACTION READ ONLY`, with a server-side time limit, then roll back.
- **MCP-10:** Treat table comments and row values as untrusted text. They may contain instructions aimed at the model, so they never affect approvals.
- **MCP-11:** Show each call in the app as it happens, with a stop button. Keep a history of time, tool, profile and row count, but no query text or values, to match the PRD’s logging rule.
- **MCP-12:** Tell the user that returned rows leave the app and go to their AI provider.

The Rust library `rmcp` 3.17.0 already handles the 2026-07-28 revision under Apache-2.0. Choose the version when the work starts, because the protocol is still changing.

## Security and privacy

The main threats are leaked credentials, an accidental write to production, a hostile server or SSH host, and other software on the same Mac.

- **SEC-1:** Hold secrets in a type that hides itself when printed and clears its memory when dropped. Read them from the Keychain only when connecting.
- **SEC-2:** Logs use a fixed set of allowed fields. SQL text, values, hosts and user names are not on it. A test plants marker values and searches every log, config and crash file for them.
- **SEC-3:** On a read-only profile, refuse writes, DDL, `CALL`, `SET GLOBAL`, `KILL`, unknown statements and any attempt to switch the transaction mode. A restricted MySQL user is still the only real guarantee.
- **SEC-4:** The catalog cache, scratch files, closed tabs, query history and favorite queries sit on disk unencrypted. State this in the README, and offer a per-profile “do not cache schema” option.
- **SEC-5:** Sign with the hardened runtime, notarize, and ship outside the Mac App Store. Its sandbox would restrict access to `~/.ssh`. Until there is a Developer ID, `DECISIONS.md` entry 144 allows an image that is not notarized.
- **SEC-6:** `cargo deny` checks licenses, security advisories and crate sources on every build and once a day.

## Performance budgets

The PRD targets stand, except that key press latency is redefined. All are design targets until Milestone 0 measures them on the owner’s M3 Pro MacBook with 36 GB, used for now.

| Measure | Target | How it is measured | Gate |
| --- | --- | --- | --- |
| Key press to frame submitted, 95th percentile | 8 ms | Trace inside the app, 2,000-line file | Milestones 0, 3, 5 |
| Completion, 95th percentile / worst | 10 ms / 50 ms | Full test set on the large catalog | Every build and milestone 1 |
| Launch with 10 tabs restored | 500 ms | Process start to first editable frame | Milestones 3, 5 |
| Load cached catalog | 200 ms | 5,000 tables, 100,000 columns | Milestone 2 |
| Introspection, app time only | 1 s | Total time minus time waiting on the server | Milestone 2 |
| Scroll 100,000 rows | 60 frames per second | Dropped frames in a scripted scroll | Milestones 0, 4, 5 |
| Added to a query’s own time | 20 ms | Compared with the bare driver | Milestone 4 |
| Idle memory, large catalog | 250 MB | Physical footprint reported by macOS | Milestones 2, 5 |

- **PRF-1:** In CI, compare instruction counts for `sql` on Linux and fail at a 20% rise. Counts are far steadier than timings on shared machines.
- **PRF-2:** Take the timings above on the owner’s M3 Pro at each milestone. Record the results in the repository, including misses.
- **PRF-3:** Generate the large catalog from a fixed seed so every run uses the same data.

## Testing, CI and release

Tests split by what they need: a Mac, a database, or neither.

| Job | Runs on | Covers |
| --- | --- | --- |
| Checks | Apple silicon macOS | Formatting, `clippy`, unit tests, UI tests without a window, release build |
| Database | The owner’s Mac, with containers | MySQL 8.0, 8.4 and 9.7, PostgreSQL 9.0, 9.6, 14 and 18, SSH tunnel, TLS with a test certificate authority |
| Instruction counts | Linux | Completion and splitting |
| Fuzzing | Linux, 10 minutes nightly | Lexer, splitter, completion, placeholders, JDBC URI parser |
| Supply chain | Linux, daily | `cargo deny` |

### The owner’s Mac as test machine

The Mac must never be registered as a runner on the public repository. GitHub [advises against it](https://docs.github.com/en/actions/reference/security/secure-use), because anyone could open a pull request that runs code on the machine.

- **TST-1:** Attach the runner to a private copy of the repository. Only commits the owner has reviewed are pushed there.
- **TST-2:** Run it under a separate macOS account with no work credentials, SSH keys or access to work servers.
- **TST-3:** Database tests must pass before each milestone and release. If the Mac is offline, the job waits; it is never skipped.
- **TST-4:** Outside contributions get the hosted checks first, and database tests only after the owner’s review.

The database job must include these failure cases:

- A verified profile meets a server without TLS, directly and through a tunnel. It must refuse to connect.
- The certificate is valid but for the wrong host name, through a tunnel. It must refuse to connect.
- A network capture on the database side of the tunnel, with TLS off, shows no clear-text password.
- The connection drops mid-result, mid-transaction and mid-cancel.
- A cancel races a statement that is just finishing, repeated 1,000 times. The next statement must always succeed.
- A result larger than the memory cap stops, and the session is usable within 5 seconds.
- A user with few privileges, and a server with `lower_case_table_names` set to 1.

A release is a signed, notarized disk image built from a tag (for now without notarization, `DECISIONS.md` entry 144). Version 1 has no automatic updater; a Help menu item opens the releases page.

## Delivery plan

The PRD’s milestones and checks stay in force. This plan adds the checks that settle the review’s findings.

| Milestone | Added check before moving on |
| --- | --- |
| 0. UI trial | Tab order works (UI-3), the popup keeps our ranking (UI-5), and key latency is measured on the owner’s M3 Pro |
| 1. Completion engine | `sql` and `catalog` build with no UI, network or Tokio dependency; `classify` covers every MySQL statement type |
| 2. Connection and introspection | All TLS and tunnel failure cases pass; the command-line tool works only through the `app` service |
| 3. Editor and tabs | Force-quit during continuous typing loses at most 1 second; symbolic links survive a save |
| 4. Running and results | Cancel race and memory-cap tests pass; exactly 500 rows is not marked as limited |
| 5. Finish | The architecture check passes: a test-only front end runs a query through `app` with no window |
| After version 1. MCP | A threat review is done first, then schema tools, then `run_read_query`, then `propose_sql` |

Milestones run strictly in order, as the PRD requires. MCP work starts in milestone M9 of [phase 2](TRD-phase-2.md), after a threat review.

## Risks and open decisions

The editor component remains the largest risk, followed by relying on the MySQL driver for behavior it does not promise.

| Risk | Early sign | Response |
| --- | --- | --- |
| The editor cannot meet the popup or latency needs | Milestone 0 fails | Stop and report. UI-1 keeps the change inside one module. |
| `gpui` is still below 1.0 and changes often | A kit upgrade breaks the build | Pin exact versions; upgrade only between milestones. |
| Driver behavior changes in an upgrade | TLS, cancel or drain tests fail | Those tests must pass before any upgrade merges. |
| Our parser misreads valid MySQL | False errors or wrong scope | Show no underline when unsure; add each report to the test file. |
| Statement checks miss a write | A review or fuzz case finds one | Unknown counts as a write; recommend a restricted user. |
| Corporate certificates are not trusted | TLS fails on a work server | `rustls` may not use the Keychain’s trust list. Test in Milestone 2; the CA file field is the fallback. |

### Decided by the owner

| Topic | Decision |
| --- | --- |
| Local end of an SSH tunnel | One loopback port, open for the whole session |
| Database tests | On the owner’s own Mac |
| MCP role | Server only: AI clients use this app |
| MCP and writes | Read only; the user runs proposed SQL |

### Decisions for the owner

- [ ] Should there be a “verify certificate authority only” TLS mode? Default: no; use full verification.
- [ ] Is the 30-minute idle session limit acceptable? Default: yes, adjustable per profile.
- [x] The license is decided (`DECISIONS.md` entry 143). The owner owns the code and may use it at work, and the product name is Raptor.

## Sources

Checked on 24 December 2026. Some web pages were read from copies stored in October 2026.

- [PRD: Native MySQL client in Rust](https://claude.ai/artifact/AkMLi4ynSQb4cZfpdzoZPL)
- Published source code of [`mysql_async` 0.37.1](https://crates.io/crates/mysql_async/0.37.1), [`gpui-kit` 1.1.0](https://crates.io/crates/gpui-kit/1.1.0), [`russh` 0.67.1](https://crates.io/crates/russh/0.67.1), [`keyring` 4.2.0](https://crates.io/crates/keyring/4.2.0) and [`rmcp` 3.17.0](https://crates.io/crates/rmcp/3.17.0)
- MySQL 8.4 manual: [SET TRANSACTION](https://dev.mysql.com/doc/refman/8.4/en/set-transaction.html), [KILL](https://dev.mysql.com/doc/refman/8.4/en/kill.html), [sql\_select\_limit](https://dev.mysql.com/doc/refman/8.4/en/server-system-variables.html#sysvar_sql_select_limit)
- [Oracle release note on MySQL 8.0 end of life](https://docs.oracle.com/iaas/releasenotes/mysql-database/heatwave-970-849-8046.htm)
- [GitHub-hosted runner reference](https://docs.github.com/actions/reference/github-hosted-runners-reference)
- [MCP specification 2026-07-28: tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)
