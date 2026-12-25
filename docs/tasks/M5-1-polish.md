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

Built: a sentence and an action for each of the ten states, `crates/ui/examples/states.rs` to open or draw each one, a theme guide with an example (`docs/themes/`), and 5 window tests in `crates/ui/tests/window/states.rs`. Pictures and the check against the visual rules: `docs/reports/M5-states.md`.

Found and fixed: shortcuts stopped working after a click on a button that then disappeared, such as Stop. The kit faded scrollbars for up to 500 ms. Muted text on a tinted status bar had a contrast of 4.15:1, below 4.5:1.

New: the action "Stop Connecting or Loading", and small buttons in the status bar for Stop and Refresh Schema.

Open: the owner has not commented on the pictures yet. Not tested: VoiceOver, right-click menus, a display that is not Retina.

For other tasks: `SampleState` has `login_gate` and `unreadable`.
