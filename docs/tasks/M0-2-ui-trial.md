# M0-2: UI trial

- **Depends on:** M0-1
- **Owns:** `trials/ui/` (its own workspace, excluded from the main one) and `docs/reports/M0-ui-trial.md`.

## Goal

Find out whether the `gpui-kit` editor and table can carry the product. This is the largest technical risk, so an honest failure is a useful result.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Main risk; Autocomplete (When it appears, Autosuggestions); Performance targets; Milestone 0. TRD: findings 9 and 11; UI layer (UI-2 to UI-5); CMP-6; Performance budgets.

## Build

- Check the build first. This Mac has only the Command Line Tools, and `gpui` may need full Xcode to compile Metal shaders. If so, look for a supported runtime-shader option, otherwise install Xcode, which the owner has approved. Ask the owner if it needs their Apple ID or password.
- A throwaway app with one editor and one grid, using fake suggestions and generated rows.
- A popup and gray inline text through `CompletionProvider`. Bind Tab ourselves: popup first, then inline text, then indent. Set the inline delay ourselves instead of the kit's 300 ms.
- Test whether the popup re-sorts or filters our list, and whether it can update while open without moving the selection.
- Test whether the editor accepts outside highlight tokens (CMP-6), diagnostics underlines and Option+Esc.
- Measure key press to frame submitted with a 2,000-line file, and dropped frames while scrolling 100,000 rows.
- Find the lowest working macOS version. If only one version is available to test, say so rather than infer it.

## Done when

- The report answers each question above with evidence, numbers and the machine used. The gate uses the owner's M3 Pro (`DECISIONS.md` entry 8).
- It ends with go, go with our own popup, or stop.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Reusable product code, visual design, and switching frameworks.

## Report

**Verdict: go, with our own popup.** Full report: [M0-ui-trial.md](../reports/M0-ui-trial.md).

- Built `trials/ui/` with 12 behavior tests and a measuring mode.
- Typing in a 2,000-line file: 7.91 ms at the 95th percentile without the wait for the display, 11.11 ms with it. Target 8 ms (`DECISIONS.md` entry 17).
- Scrolling 100,000 rows: about 144 frames per second.
- The kit's popup resets the selection on update, so M3-3 must draw its own.
- Not tested: any macOS version other than 26.5.1, input methods, VoiceOver.
