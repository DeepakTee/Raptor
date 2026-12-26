# M6-2: Parameters

- **Depends on:** M6-1
- **Owns:** The placeholder modules of `crates/sql/`, the run and policy modules of `crates/app/`, the value form in `crates/ui/`, and `crates/cli/src/run.rs`.

## Goal

Run a statement with placeholders, with values that can never change its structure.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Query parameters. TRD: Changes to shared contracts; PAR-1 to PAR-9; CTR-1 to CTR-3; Security review.

## Build

- First, in a commit of its own: `Command::Run.values`, `Refusal::NeedsValues`, `Language::placeholders` and `Language::fill`.
- Placeholders found by the lexer of each dialect, and filled as literals.
- The gate judges the filled text. The history keeps it. Error positions are mapped back to the tab.
- The form: one field for each name, text, number or `NULL`, a suggested type from the compared column, and the values of an `ENUM`.
- The last values stay in the memory of the tab.
- Values as arguments of the command-line tool, in a way that does not suggest passing secrets.

## Done when

- A new fuzz target shows that filled text has the same tokens, with one literal for each placeholder and an optional sign.
- Tests cover casts, `:=`, slices, JSON operators, strings, comments and routine bodies in both dialects.
- A read-only profile and the question about a missing `WHERE` work on filled statements.
- Lab tests run statements with values on both databases.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

Prepared statements. Raw SQL as a value.

## Report

Built on 26 Dec 2026. Choices are in `DECISIONS.md` entries 153 to 160.

- `crates/sql/src/placeholder.rs` finds and fills placeholders for both dialects. `fill` reads its own output again and refuses anything but one literal for each placeholder. The lexers know `:name`; PostgreSQL's follows brackets to leave slices alone.
- `run::plan` in `app` fills each statement before it is classified, and again when the session is open or SQL is read in another way. The gate, the server, the history and the schema refresh all get that text.
- `NeedsValues` has names, places and what fits. `NeedsConfirmation` now has the filled texts, and `StatementStarted` the text that was sent.
- The form is `crates/ui/src/values.rs`. The tool has `--value`, `--number` and `--null`.

Checked:

- `scripts/check.sh` passes. The lab tests pass: 110 tests in five suites. On MySQL 8.0, 8.4 and 9.7 and PostgreSQL 9.0, 9.6, 14 and 18, a text with quotes, backslashes and SQL comes back unchanged, with and without backslash escapes.
- The new fuzz target `placeholders` ran for 61 seconds, 1,584,705 inputs, without a find. The other targets were not run again, although both lexers changed; the nightly job covers them.
- Completion takes 7.3% more instructions than the stored baseline, and splitting 0.1%. The limit is 20%. How much of it comes from this task was not measured.

Not as planned:

- The contracts are not in a commit of their own. Those of `sql` came first with their code, and those of `app` with the front ends, because a field that nobody fills could not be tested.
- The form has one line for each value, so a text with a line break cannot be typed.
- After `BETWEEN`, `LIKE` and in `VALUES (…)`, the form does not know the column and suggests text.
- A negative number before a cast, as in `:n::text`, becomes `-5::text`, where PostgreSQL applies the cast first.
- The form was looked at in pictures of a window without a screen, in the light and the dark theme, and not with VoiceOver.

For later tasks:

- Whatever runs a statement in another way, such as Explain, must use the filled text: `run::plan`, then `Planned::text`. Never send `run.text[span]`.
- Error positions of a filled statement go through `Filled::original`.
- `Sent::version` in `ui` is empty when the text is not the editor's.
