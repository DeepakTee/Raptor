# M5-1: States, themes and accessibility

- **Depends on:** M4 gate
- **Owns:** `crates/ui/` presentation, theme files, `docs/reports/M5-states.md`.

## Goal

Every situation looks intended, in both themes.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: User interface (all). TRD: UI-6, UI-7.

## Build

- All ten states in the PRD's list, each with one plain sentence and an action. Add a way to open every state for review without a real server.
- Complete light and dark themes, with an automated contrast check of at least 4.5:1.
- Spacing, type, row height and corners checked against the PRD. Animation at most 120 ms, and none on typing, completion or scrolling.
- Visible focus and a full keyboard pass through every action.
- An example theme file and a short format guide.

## Done when

- Screenshots of each state in both themes are in the report for the owner to review.
- The contrast check runs in CI.
- The owner's comments are addressed or listed.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

New features and new layouts.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
