# Raptor

A native SQL client for MySQL 8.0 and later and PostgreSQL 9.0 and later, for Macs with Apple silicon. It is written in Rust and built around two things: autocomplete that knows your schema, and speed.

![Raptor with a query and its result](docs/reports/images/states/limited-result-light.png)

- **Autocomplete** for tables, columns, aliases, subqueries and whole `JOIN` conditions from foreign keys. It works while you type and also while a schema is still loading.
- **Go to definition**: from a name to its table, view, column or routine, or to the place in the query that introduces it. If two things fit, Raptor says so instead of guessing.
- **Connections**, direct or through SSH, with TLS. Paste a `jdbc:mysql://`, `mysql://`, `jdbc:postgresql://` or `postgresql://` address to fill in the form.
- **Queries in `.sql` tabs** that survive a crash, each with its own database session and transaction.
- **Results** in a grid for hundreds of thousands of rows. Copy some cells or all of it or export all of it to a file, as CSV, TSV, JSON, Markdown or `INSERT`, with or without column names. Pin a result to compare it with the next one.
- **Find and filter** in the loaded rows, without running anything again. Keep only the rows with a match, or those with the same value as a cell. Copies and exports take what is shown.
- **Follow a foreign key** from a cell to the row that it points to, or to the rows that point to it. They appear beside the result, with the query that read them.
- **Query history**: every statement that you ran, searchable, with its connection, outcome, how long it took and how much came back.
- **Favorites**: keep an important query under a name and an alias. Type the alias where a statement begins, and autocomplete offers the whole query. A favorite can be for one kind of database or for all.
- **Placeholders**: write `:name`, or `?` in MySQL and `$1` in PostgreSQL, and Raptor asks for the values before it runs the statement. A value can never change what the statement does.
- **Explain**: see the server's plan as a tree, with full scans and the most expensive step marked, without running the statement. **Explain and Run** adds real rows and times.
- **Caution with writes.** Raptor asks before an `UPDATE` or `DELETE` without `WHERE`, refuses writes on connections that you mark read-only, and never runs a statement again by itself.

It is not finished: there is no download yet. It has been tested on one Mac, with macOS 26.

## Build it

You need a Mac with Apple silicon, macOS 15 or later, the Command Line Tools (`xcode-select --install`) and [rustup](https://rustup.rs). Rust itself installs on the first build, in the version that `rust-toolchain.toml` names. With Homebrew's `rustup`, put its folder first in the path:

```bash
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
```

Then make the app:

```bash
scripts/release/build.sh
open target/release-app/Raptor.app
```

Move `Raptor.app` to your Applications folder to keep it. An app that you built yourself is signed only for your Mac. To run without making an app, use `cargo run --release -p raptor-ui`.

## First steps

1. Choose **New Connection**, paste an address or fill in the form, and press **Test Connection**, then **Save**.
2. Write a query. Suggestions open by themselves; `⌃Space` or `⌥Esc` opens them at any time.
3. `⌘↩` runs the statement under the cursor, or the selection. `⌘.` cancels it.

| Action | Shortcut |
| --- | --- |
| Every command | `⇧⌘P` |
| Run the statement / the whole file | `⌘↩` / `⇧⌘↩` |
| Explain without running | `⌥⌘↩` |
| Cancel | `⌘.` |
| Query history | `⌘Y` |
| Add to favorites / list them | `⌘D` / `⇧⌘D` |
| Find in the results (there, or in the query) | `⌘F` |
| Next / previous match in the results | `⌘G` / `⇧⌘G` |
| Pin a result, or unpin it | `⌥⌘P` |
| Copy cells / choose a format | `⌘C` / `⇧⌘C` |
| Go to table | `⌘P` |
| Go to the definition of a name | `F12` or `⌘` click |
| Schema / editor / results | `⌘1` / `⌘2` / `⌘3` |
| New tab / close / reopen | `⌘T` / `⌘W` / `⇧⌘T` |
| Choose connection / schema | `⌘K` / `⇧⌘K` |
| Refresh schema | `⌘R` |
| Show or hide the schema tree | `⌘B` |

There is also a command line tool, which prints suggestions, definitions, plans and results: `cargo run -p raptor-cli -- --help`.

## Your data

- **Passwords** are in the macOS Keychain, never in files. Raptor sends nothing to anybody but your servers: no telemetry and no search for updates.
- **Not encrypted on disk:** the schema cache, scratch files, the text of closed tabs, the query history and your favorites. Anybody who can read your user folder can read them. They can contain table names, comments and whatever you typed. For the cache, turn off **Keep table and column names on this Mac** in the connection's form. **Clear Query History** in the command palette empties the history. It has statements with the values that you gave for placeholders. Statements that set the password of a database account are never in it. Use FileVault for the rest.
- **Logs** contain error codes and times, but no SQL, values, hosts or user names.

| What | Where |
| --- | --- |
| Connections, settings, themes, favorites | `~/Library/Application Support/Raptor/config` |
| Scratch files, closed tabs, session, query history | `~/Library/Application Support/Raptor/data` |
| Schema cache | `~/Library/Caches/Raptor` |
| Logs | `~/Library/Logs/Raptor` |

To remove Raptor, delete the app, these folders, and the entries named Raptor in Keychain Access.

## Known limits

- MySQL 8.0, 8.4 and 9.7 are tested. MariaDB and older versions are not supported.
- PostgreSQL 9.0, 9.6, 14 and 18 are tested. Before 9.3 there is no TLS, so connect through SSH with encryption turned off.
- Explain asks before a statement that calls your own functions, because the server could run them while it plans. On MySQL it refuses that in a write and in an open transaction, and it refuses a write that names a view. One gap is left there: if a view calls a function that writes to a temporary table, Explain can change that table.
- On MySQL, `ROW_COUNT()` answers -1 after a write with warnings, unless it already stood after that write in the tab when it ran. Raptor reads the warnings in between.
- A foreign key is followed only from a column that certainly comes straight from its table. On MySQL that leaves out columns that come through a subquery in `FROM` or a `WITH`, because the server gives them another column's name. Relations that are not declared as foreign keys are not known.
- Results cannot be edited. There is no SQL formatter and there are no charts.
- A result is kept in memory, up to 1 GB for all tabs together. Then Raptor stops loading and asks.
- After a lost connection, open transactions, temporary tables and session variables are gone. Raptor says so and connects again with the next run.
- When an app that you built yourself changes, macOS asks again whether it may read its Keychain entries.
- Not tested: macOS 15, VoiceOver, input methods for languages such as Japanese, and files on network drives.

## More

- [Overview](docs/README.md): what is done, what comes next, and all other documents
- [Themes](docs/themes/README.md): how to write one
- [EXTENDING.md](EXTENDING.md): adding an engine, a way to connect, or a schema detail
- [docs/testing.md](docs/testing.md): the tests and the database lab
- [docs/PRD.md](docs/PRD.md) and [docs/TRD.md](docs/TRD.md): what it should do, and how

## License

Raptor is free for personal and other noncommercial use, and you may change it for yourself. **Using it for work at a company needs a paid license**, which is not on sale yet. Nobody may sell it or pass it on, changed or unchanged. The terms are in [LICENSE.md](LICENSE.md): the PolyForm Strict License 1.0.0, with a permission for your own changes added. The source is public, but this is not an open-source license. Pull requests cannot be accepted yet, because there is no agreement for contributors.

Software by others that is part of the app keeps its own licenses. The app lists them in `Contents/Resources/Third-Party Licenses.txt`.
