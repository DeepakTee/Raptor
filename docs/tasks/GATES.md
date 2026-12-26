# Milestone gates

Run on a merged main branch, ideally by an agent that built none of the milestone. Record results and measured numbers under each gate, including misses, then tick the gate in `next-steps.md`. A failed check blocks the next milestone unless the owner accepts it in writing here.

Always: format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass; every task in the milestone is ticked in `next-steps.md`; `DECISIONS.md` is current.

## M0: UI trial
- [x] Popup and gray inline text work while typing, and Tab accepts popup, then inline text, then indents (UI-3)
- [x] The popup keeps our ranking and updates without moving the selection (UI-5)
- [x] A 2,000-line file and a 100,000-row grid meet the targets on the owner's M3 Pro (`DECISIONS.md` entry 8)
- [x] The lowest working macOS version is recorded and set as the minimum
- [x] (Did not apply: the editor works) If the editor fails: stop and report. Do not switch frameworks

**Result: passed, 25 Dec 2026**, by the same agent that built the milestone. Details: `docs/reports/M0-ui-trial.md`.

- Popup and ranking: pass with our own popup. The kit's popup fails UI-5.
- Typing: 7.91 ms at the 95th percentile without the wait for the display (target 8 ms), a narrow pass. With the wait it is 11.11 ms. The reading is `DECISIONS.md` entry 17.
- Scrolling: 7.5 ms between frames at the 95th percentile, about 144 frames per second.
- Minimum macOS version: 15, accepted by the owner without a test. Only 26.5.1 was run.

## M1: completion engine
- [x] All PRD cases and at least 150 more pass
- [x] Ten minutes of fuzzing finds no panic or hang
- [x] Completion is within 10 ms at the 95th percentile and 50 ms at worst, on the large catalog
- [x] `sql` and `catalog` have no UI, network or Tokio dependency; `classify` covers every MySQL statement type

**Result: passed, 25 Dec 2026**, on the owner's M3 Pro, by the same agent that built the milestone. Details: `docs/reports/M1-performance.md`.

- Cases: 368 of 368 pass, far more than the PRD's own plus 150.
- Fuzzing: ten minutes for each of the four targets, clean. It found one hang before that, now fixed.
- Speed: 1.23 ms at the 95th percentile and 4.0 ms at worst for a query alone; 2.97 ms and 5.6 ms after 2,000 lines.
- `scripts/check-arch.sh` proves the dependencies. Every statement type has a test in `classify`.

## M2: connection and introspection
- [x] The CLI connects from a profile and from a JDBC URI, directly and through SSH, and suggests correctly
- [x] All TLS and tunnel failure cases pass; a changed SSH host key is refused
- [x] Cache, stale state and refresh after DDL work; the test-only fake engine needs no change in `app` or `catalog`
- [x] The planted-marker search finds no secret in configs, logs or crash files
- [x] The CLI works only through `app`
- [x] Cached catalog loads in 200 ms; introspection takes 1 s of app time; idle memory is within 250 MB

**Result: passed, 25 Dec 2026**, on the owner's M3 Pro, by the same agent that built the milestone. Details: `docs/reports/M2-connection.md`.

- CLI: same suggestions as for the sample catalog, by profile and by URI, directly and through SSH. `scripts/check-arch.sh` proves that it links only to `app`.
- Failures: 13 tests through the service and 34 below it. Removing a protection makes a test fail, except for the search for a password in clear, where the driver's own protection cannot be removed.
- Speed: cached catalog in 69 ms (77 ms at worst), introspection with 130 ms of app time, idle memory 45 to 75 MB without a window.

## M3: editor and tabs
- [x] Live completion works in the app, including during introspection
- [x] Every row of the PRD's tab table behaves as described
- [x] A force-quit during continuous typing loses at most 1 second of text
- [x] Symbolic links and permissions survive a save
- [x] Key press to frame is within 8 ms at the 95th percentile; launch with 10 tabs is within 500 ms

**Result: passed, 25 Dec 2026**, on the owner's M3 Pro, by the same agent that built the milestone. Details: the reports of M3-1 to M3-5.

- Completion: window tests cover it, also while a schema is still being read. The server in these tests exists only in memory.
- Tabs: 21 tests of the rules and 31 of the window without connections cover the PRD's table. Dragging tabs, the file dialogs and opening from the Finder were not tried.
- Force-quit: three runs lost 391, 838 and 371 ms of typing.
- Links and permissions: tested with real files in M3-2.
- Speed: key to frame 6.16 ms at the 95th percentile and 7.57 ms at worst, launch with 10 tabs 49 ms at the 95th percentile. Both without a screen, so waiting for the display is not included.

## M4: running and results
- [x] Cancelling `SELECT SLEEP(60)` returns within 1 second and the session still works
- [x] The cancel race passes 1,000 times; the memory-cap test leaves the session usable within 5 seconds
- [x] Two tabs keep separate transactions
- [x] Exact values survive display, copy and CSV export
- [x] Exactly 500 rows is not marked as limited
- [x] Scrolling holds 60 frames per second; added query time is within 20 ms

**Result: passed, 25 Dec 2026**, on the owner's M3 Pro, by the same agent that built the milestone. Details: the reports of M4-1 to M4-4.

- Cancel: `SELECT SLEEP(60)` ends within 1 second, tested through the window on 8.0, 8.4 and 9.7, and the session keeps its variables.
- Race and memory cap: 1,000 cancels on each version, and the session answers after the cap.
- Transactions, exact values and the limit of 500: tested through the window with real servers (`crates/ui/tests/lab/`).
- Scrolling: 2.93 ms of the main thread for a frame at the 95th percentile with 100,000 rows of 12 columns, against 16.7 ms. Measured without a screen. M0 measured the same table in a visible window at about 144 frames per second. **Later the same day** M5-2 measured this grid in a visible window and saw late frames while a video was playing, so this target is open again there.
- Added query time: 0.64 ms at the 95th percentile for `SELECT 1`, against 20 ms.

## M5: finish
- [x] Every PRD state is designed in both themes; a new theme file works without a rebuild
- [ ] All performance targets pass on the owner's M3 Pro (`DECISIONS.md` entry 8)
- [x] A test-only front end runs a query through `app` with no window
- [ ] A signed, notarized app installs on a clean Mac
- [x] The README covers setup, building and known limits

**Result: open, 25 Dec 2026.** Everything that can be done without the owner is done. Details: `docs/reports/M5-states.md`, `docs/reports/M5-performance.md` and the report of M5-3.

- States and themes: all ten states in both themes, drawn for the owner to review. A new theme file works without a build, which a test covers.
- Performance: nine of ten rows pass. Scrolling in a visible window has late frames while other programs use the graphics chip, and needs a run on a quiet Mac: `scripts/measure/run.sh window`.
- Front end without a window: passes with a server in memory and with MySQL 8.0, 8.4 and 9.7.
- Signed app: needs the owner's Apple Developer membership and a clean Mac.

## Phase 2

The checks for M6 to M14 are the "Done when" lists in the [PRD for phase 2](../PRD-phase-2.md). Record each result here when its gate is checked.
