# M3-5: Connection form and schema tree

- **Depends on:** M3-1
- **Owns:** `crates/ui/src/connections/`, `crates/ui/src/schema_tree/`.

## Goal

Get from first launch to a browsable schema without reading instructions.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Connection form; JDBC URI; SSH tunnel; Introspection; Visual rules. TRD: CON-5, CON-9; CAT-4, CAT-6; SEC-3.

## Build

- The form as the PRD lays it out: basic fields visible, SSH revealed by a switch, the rest collapsed. A failed test keeps everything typed and marks the field at fault.
- JDBC paste that fills the form, shows notices and ignored parameters, and removes the password from view at once.
- Dialogs for first-use host keys, changed keys (no way to continue) and missing passwords.
- The read-only switch with the PRD's advice about a restricted MySQL user.
- Profile list and per-tab connection picker.
- A virtualized tree of schemas, tables, views, columns, keys, indexes, routines and triggers, with filter, load state, refresh, and definitions on demand. Show unknown extra details.
- Go to table (Cmd+P) through the action registry.

## Done when

- Interface tests cover form errors, JDBC paste, each dialog and tree loading.
- The tree stays smooth with 5,000 tables.
- Everything works by keyboard, and no MySQL-specific check appears in `ui`.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Table design and data editing.

## Report

Built on 25 Dec 2026.

- **Form:** `connections/form.rs`. A problem stands below the field that caused it, and a failed test changes nothing that was typed. Errors are placed by the stage that failed, never by an error code.
- **JDBC URI:** a paste fills in the form, shows what is ignored or changed, and shows the URI again without its password.
- **Questions:** new host key, changed key (only "Close"), missing password or passphrase. They wait for each other, and go away if their job ends.
- **Connections:** `connections/mod.rs` holds the list and the state of each connection. Cmd+K chooses the tab's connection, Shift+Cmd+K its schema.
- **Tree:** `schema_tree/`. Schemas, tables, views, routines, triggers, columns, keys, indexes, foreign keys, parameters and unknown details, with filter and load state. Rows point into the snapshot and hold no text.
- **Go to Table** (Cmd+P) lists every table and view, those of the current schema first, and shows the chosen one in the tree.

Measured on the owner's M3 Pro, release build, without a screen, on the large catalog (5,000 tables, 4,006 rows listed). Main thread per key, to the next frame:

| Action | Median | 95% | Worst |
| --- | --- | --- | --- |
| Move down | 0.36 ms | 0.37 ms | 0.41 ms |
| Page down | 0.50 ms | 0.53 ms | 0.65 ms |
| Open or close a schema | 0.29 ms | 0.78 ms | 2.06 ms |
| Type into the filter | 1.12 ms | 1.16 ms | 1.42 ms |

Tests: 15 window tests with a server in memory, 6 unit tests.

Not tested: the mouse and right-click menus, VoiceOver, the file dialogs, sleep and wake, and a real server through the window. The real Keychain and SSH were tested below the window in M2.

For other tasks:

- `Workspace::ask` now takes a function that builds the dialog, and queues questions. `Dialog` answers with `Reply { button, text, checked }`.
- `Workspace::use_connection` fills in `Status`; M4 sets only `Status::result`.
- `raptor_app::samples::SampleServer` is the server for window tests. Its `run` returns nothing yet, so M4-3 has to extend it.
- Quitting sends `Disconnect` for every open connection.
