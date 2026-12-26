# M6-5: Go to definition

- **Depends on:** M6-1
- **Owns:** A new module in `crates/sql/src/query/`, and its use in `crates/ui/src/editor/` and the workspace.

## Goal

Jump from a name to what it means.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Go to definition; Shortcuts. TRD: DEF-1 to DEF-3; CTR-1 to CTR-3.

## Build

- First, in a commit of its own: `Command::Define` and `Language::define`.
- Tables, views, routines and columns open the details panel. Aliases, CTEs and derived tables move the cursor.
- F12, and Cmd+click if the kit reports it with a text position. Settle that **Check first** and record it in the report.

## Done when

- Tests cover each kind of name in both dialects, shadowed names, and two sources that fit.
- An unknown name gives one sentence.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Finding all uses of a name.

## Report

Built on 26 Dec 2026. Choices are in `DECISIONS.md` entries 177 to 182.

- `Command::Define`, `Language::define` and the answer `Defined` came first in a commit of their own.
- `crates/sql/src/query/define.rs` finds the definition. The parser notes how the name under the cursor is used, without reading the statement in another way than usual, and the scope of completion says what the sources are. Where completion takes the most likely table, this looks again and wants a single one.
- `crates/ui/src/workspace/define.rs` asks with F12 and shows the answer. Details have lines for the column that was asked for. The tool has `raptor-cli define`.

**Check first (DEF-3):** yes. The kit's editor has `index_for_mouse_position`, which turns the place of a mouse event into a place in the text, and says that apps should use it for gestures of their own. It also has a provider for definitions with Cmd+click, which is not used (entry 180).

Checked:

- `scripts/check.sh` passes. The lab tests pass: 118 tests in five suites. The command-line tests now also ask for definitions on all seven database servers.
- About 160 statements, many of them in both dialects: tables, views, routines, columns, aliases, CTEs, derived tables, shadowed names, two sources that fit, names that are not certain, and schemas that are not loaded.
- F12, Cmd+click, an unknown name and an answer that comes late, through the window without a screen.
- The fuzz target `completion` now also asks for definitions: 182,347 inputs in 61 seconds, without a find.

Not as planned:

- Nothing of the task was left out.

What remains open:

- Some certain names have no answer, because the rules are strict: names inside `USING`, statements that the parser reads with a gap, names of schemas, indexes, windows and types, and columns that a PostgreSQL function returns without a list.
- A table that the session created as temporary, but not in this file, is not known. If it hides a table, the details of the hidden one open. The same holds for a MySQL function of the user's with the name of a server's function that Raptor does not list.
- Not tested: Cmd+click on a real screen, and the panel with VoiceOver.

For later tasks:

- **M8, refactoring:** `define` gives the place that introduces a name. Its reverse, all uses of a place, does not exist. `scope::Column::place` and `Item::Value::span` say where a column of a query is named.
- `Input::asked` notes what one name is used as. Use it for any question about a name that is complete, and the cursor only for completion.
