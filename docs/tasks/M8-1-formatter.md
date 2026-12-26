# M8-1: Formatter

- **Depends on:** M7 gate
- **Owns:** A new module in `crates/sql/src/query/`, its use in `crates/ui/src/editor/` and the workspace, and the settings for it in `crates/store/`.

## Goal

Lay out SQL in one Raptor style, and never change what it means.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: SQL formatter; Shortcuts; Rules for every feature. TRD: FMT-1 to FMT-5; Changes to shared contracts, `Language`; CTR-1 to CTR-3; Performance budgets. In the first TRD: CMP-2 and CMP-3.

## Build

- First, in a commit of its own: `Language::format`, which returns edits or a reason, and the command for it. Both dialects.
- The style: clauses on lines of their own, lists and conditions indented below them, short statements on one line. Comments stay where they belong.
- The check of FMT-2, also in release builds: the same tokens before and after, apart from space and the case of keywords.
- Left alone, with a sentence: a statement with gaps, past the limits of CMP-2, or with executable comments. The body of a routine stays as it is.
- Three settings: indent width, keyword case, and commas at the end or the start of a line. Old settings files still load.
- **Format**, with Cmd+Option+L and in the palette: the selection, the current statement or the whole file, as one step to undo. The cursor stays at its token.
- The command-line tool formats, too.

**Check first**, and record it in the report: whether a space can change the meaning of tokens that stay the same. Known cases are `COUNT (*)` without `IGNORE_SPACE`, `- -1`, `/*+ hints */`, and texts next to each other, which PostgreSQL joins only across a line break.

## Done when

- Formatting twice gives the same text as once, on all completion cases, in both dialects and with every setting.
- A new fuzz target shows the same, and that the tokens never change.
- On the lab, formatted statements return the same rows as before.
- 1,000 lines take 50 ms or less, measured.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

More settings, formatting while typing or saving, and refactoring (M8-2).

## Report

Not started.
