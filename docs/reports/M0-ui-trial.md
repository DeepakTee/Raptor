# M0 UI trial

25 December 2026. MacBook Pro, M3 Pro, 36 GB, macOS 26.5.1. `gpui-kit` 1.1.0, `gpui` 0.3.0, Rust 1.100.1, release build for timings.

**Verdict: go, with our own popup.** The kit's editor and table can carry the product. The kit's completion popup cannot, because it loses the selection whenever its list is updated.

Code: `trials/ui/`. Behavior was checked by 12 tests that send real key events (`cargo test` there), and by screenshots of the running app.

## Questions and answers

| Question | Answer | Evidence |
| --- | --- | --- |
| Does it build without full Xcode? | Yes. `gpui-kit` turns on runtime shaders. It does need a Rust newer than 1.92 | Built with the Command Line Tools |
| Popup while typing? | Yes, the kit's and ours | Tests, screenshot |
| Gray inline text while typing? | Yes, through `inline_completion`, with our own delay (0 ms) instead of 300 ms | Test, screenshot |
| Tab: popup, inline text, then indent? | Yes, with our binding. The kit's own popup ignores Tab, as the TRD says | `tab_takes_popup_then_inline_then_indents`, `kit_popup_ignores_tab` |
| Does the kit's popup sort or filter? | No, it keeps our order | `kit_popup_keeps_our_ranking` |
| Can the kit's popup update without moving the selection? | **No.** Each update selects the first row again | `kit_popup_loses_the_selection_when_updated` |
| Can ours? | Yes | `ours_updates_in_place_without_moving_the_selection` |
| Highlight tokens from our lexer (CMP-6)? | Yes, through `InputHighlighter`, so the kit's grammar is not needed | Screenshot |
| Diagnostic underlines? | Yes, but every edit clears them all | Screenshots before and after a key press |
| Option+Esc? | Yes | `popup_wins_over_inline_text_when_both_apply` |

## Timings

The window was visible and focused, on an external 2560 x 1440 display at 144 Hz (6.94 ms per refresh).

**Typing, 2,000-line file, 700 keys 43 ms apart, target 8 ms at the 95th percentile**

| Measure | p50 | p95 | p99 | Max |
| --- | --- | --- | --- | --- |
| Key handler | 1.40 ms | 2.37 ms | 5.07 ms | 6.99 ms |
| Draw and submit | 4.43 ms | 5.54 ms | 5.89 ms | 6.70 ms |
| **Both added, without the wait for the display** | | **7.91 ms** | | |
| `gpui`'s input latency, with that wait | 5.02 ms | **11.11 ms** | 13.25 ms | 13.94 ms |

- **Without the display wait it passes, narrowly.** 7.91 ms adds two separate 95th percentiles, so the true figure is probably a little lower.
- **With the wait it misses.** A key can wait up to 6.94 ms for the next refresh before any drawing starts. No app could meet 8 ms on a 60 Hz display counted that way, and TRD finding 9 redefined the target to avoid exactly that. `DECISIONS.md` entry 17 therefore excludes the wait.
- `gpui`'s histogram kept only 208 samples, including some from two attempts that lost focus. Treat the last row as approximate.
- Work per key is about 1 ms when the CPU is busy (p95 1.09 ms with no gap between keys). Most of the time above comes from the CPU slowing down between keys.
- The trial redraws the whole grid on every key and lexes the whole file on the main thread. Caching the grid's view halved the work with no gap between keys (p95 1.09 to 0.67 ms), but made no measurable difference with 43 ms gaps.

**Scrolling 100,000 rows by 8 columns, one wheel event per frame, target 60 frames per second**

| Speed | Draw and submit p95 / max | Gap between frames p50 / p95 / p99 |
| --- | --- | --- |
| 300 px per frame | 3.25 / 10.67 ms | 6.92 / 7.48 / 8.86 ms |
| 2,400 px per frame | 3.29 / 13.46 ms | 6.95 / 7.42 / 8.74 ms |

**Passes**, at about 144 frames per second. Each run also had six gaps of about 500 ms. These are very likely caret blinks after the scroll had ended: 1,200 frames take 8.3 s of the 11 s that were measured, and the caret blinks every 500 ms. The harness now stops when the scroll does, but this was not measured again.

## Lowest macOS version

**Set to 15, not tested.** Only 26.5.1 was available. The owner chose 15 on 25 December 2026, the version the PRD says the UI library documents. In the source, `gpui` compiles shaders for macOS 12 and has a fallback for versions before 14, so 15 is plausible. M5-3 must run the app on macOS 15.

## What M3 needs to know

- **Popup:** answer `CompletionProvider::completions` with an empty list so the kit's popup never opens, and draw ours in a `deferred` element placed by `prepaint_caret_geometry()`. Insert with `insert_completion`.
- **Keys:** wrap the editor in a key context only while the popup is open, and bind Tab, Enter, arrows and Esc under `"<Context> > Input"` after `gpui_kit::init`. Call `cx.propagate()` to fall back to the kit's Enter.
- **Re-entrancy:** the editor calls the provider at once from `show_completions`. Calling it while updating a view that the provider also updates panics. Defer it.
- **Inline text:** the kit does not know our popup is open. Return nothing from `inline_completion` while it is.
- **Diagnostics:** apply them again after every edit.
- **Highlighting:** `InputHighlighter::update` runs on the main thread. Lex in the background and shift the old tokens until the new ones arrive.
- **Not tried:** input methods for other languages, VoiceOver, and a popup near the bottom edge of the window.

## Running it again

`cargo run --release` in `trials/ui`, with `--measure` (visible window, click it to start) or `--work` (processing time only, works hidden). `GPUI_KIT_DRIVER=stdin cargo run --features driver` accepts `key` and `screenshot` commands.
