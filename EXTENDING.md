# Extending Raptor

There are two database engines, MySQL and PostgreSQL, two ways to connect, three introspection steps, and themes that come as files. Each of these sits behind one interface. Apart from the engine, the interfaces have had only one real user each, so expect them to change when a second one arrives.

`scripts/check-arch.sh` enforces which crate may use which. `CLAUDE.md` explains the crates.

## A database engine

1. **Language.** Implement `Language` (`crates/sql/src/language.rs`) in a module beside `crates/sql/src/mysql/` and `postgres/`. It splits, highlights, classifies, completes and quotes. Every method is pure and must accept any text. A statement that you cannot classify is `StatementKind::Unknown`, which counts as a write. For another SQL dialect, also implement `Dialect` (`crates/sql/src/query/mod.rs`): the parser, scope, completion and diagnostics are shared.
2. **Engine and session.** Implement `Engine`, `Session` and `Canceller` (`crates/db/src/engine.rs`) in a module beside `crates/db/src/mysql/` and `postgres/`. Driver types, error codes and catalog queries stay in that module.
   - Connect to `route.dial`, but check the TLS certificate against `route.verify_host`. Through a tunnel they differ. Keep the `Route` for as long as the session lives.
   - Send exact numbers as text, never as floating point.
   - `cancel` must not reach a later run than the one it names.
   - For plans, set `capabilities().explain` and implement `explain`, `read_plan` and `Session::plan`. `plan` must make sure that the server writes nothing while it plans, or fail. Set `guards_every_plan` only if it can do that for writes and in an open transaction, too. Find out what the server runs then; do not trust its manual.
   - Say in `ColumnMeta::origin` where a result column comes from, if the server tells, and answer `Session::origins`. Find out what the server sends for derived tables, views and temporary tables. If a name can be wrong, let `Language::row_source` say `Unknown` for it.
   - Answer `capabilities()` honestly. The window asks for these and never for the engine's name.
3. **Register it.** Add an `EngineKind` with a name to the `engines` of `Setup::default` (`crates/app/src/local.rs`). A profile saves this name in its `engine` field, so never change it later.
4. **URIs.** With `owns_uri`, `read_uri` and `write_uri`, a pasted URI chooses the engine. The connection form offers every registered engine, and asks for a database if `capabilities().databases` is set.

`crates/app/src/samples.rs` holds a small engine in memory that shows the least you need. `crates/app/tests/headless/main.rs` uses it without a window.

## A way to connect

1. Implement `Transport` (`crates/db/src/transport.rs`) in a module beside `crates/db/src/ssh/`. `open` returns a `Route`. For a tunnel, use `Route::tunnel`, which keeps the tunnel open until the last session on it ends.
2. A tunnel must listen on a TCP port of `127.0.0.1`. Never use a Unix socket: the MySQL driver silently skips TLS on one.
3. Add its settings to `Profile` (`crates/store/src/profiles.rs`) as an optional field, so that old files still load.
4. Create it in `Core::attempt` (`crates/app/src/connection.rs`), where SSH is chosen today, and add its fields to the form in `crates/ui/src/connections/`.

## A schema detail

A detail that is only shown, such as a table's collation, needs one step: add it to `ObjectDef::extra` where the object is read (`crates/db/src/mysql/introspect.rs`). The tree and the details view show any name and value they find there.

A new kind of introspection step:

1. Add a variant to `IntrospectStep` (`crates/db/src/engine.rs`) and answer it in `introspect` of the engine. Report the result as a `CatalogDelta`.
2. If the detail needs its own field, add it to the definitions in `crates/catalog/src/delta.rs` and to the snapshot. The disk cache then has another format, so raise its version in `crates/store`. An old cache is thrown away and read again.
3. Say when the step runs in `crates/app/src/connection.rs`. A step that fails marks its part as stale and keeps the old data.

## A theme

Write a file. See [docs/themes](docs/themes/README.md). To ship one with the app, add it to `crates/ui/assets/themes/` and to `well_known!` (`crates/ui/src/theme.rs`), whose test checks that it is complete and has enough contrast. Name the origin of its colors in `THEMES.txt` beside it.

To add a new color name, add it to the `colors!` lists in `crates/ui/src/theme.rs` and to every built-in file. Rust code in `ui` holds no color values.
