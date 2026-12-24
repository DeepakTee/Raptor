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

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
