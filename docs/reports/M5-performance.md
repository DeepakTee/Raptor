# M5: performance

25 Dec 2026, MacBook Pro with M3 Pro and 36 GB, macOS 26.5.1, release build. `scripts/measure/run.sh` repeats every row.

**The Mac was not quiet.** A video player, a terminal and Docker were running, with a load between 3 and 11. Times on a quiet Mac should be better, not worse. For example, typing without a screen took 6.16 ms when M3 was finished, and the same old version takes 7.3 ms now.

**One target is open:** scrolling at 60 frames per second in a visible window. See below.

| Measure | Target | Result | Passed |
| --- | --- | --- | --- |
| Launch with 10 tabs, process start to frame, window on screen | 500 ms | Median 219 to 271 ms in four runs of 10, worst 388 ms | Yes |
| Key press to frame submitted, 95%, window on screen | 8 ms | 5.61 and 6.07 ms, in two runs | Yes |
| The same without a screen | 8 ms | 7.65 to 7.84 ms in three runs, 8.26 ms in a fourth under more load | Narrow |
| Completion, 95% / worst, alone | 10 / 50 ms | 1.4 / 4.3 ms | Yes |
| Completion, 95% / worst, after 2,000 lines | 10 / 50 ms | 3.5 / 9.8 ms | Yes |
| Load cached catalog | 200 ms | 79 ms median, 91 ms worst | Yes |
| Introspection, app time | 1 s | 42 to 52 ms | Yes |
| Scroll 100,000 rows of 12 columns | 60 frames per second | Ten rounds: one without a late frame, nine with 41 to 150 of 1,198 | **Not yet** |
| Added to a query's own time, 95% | 20 ms | 0.28 ms for `SELECT 1`, 0.34 ms for 500 rows, server and network included | Yes |
| Idle memory, large catalog and 10 tabs | 250 MB | 187 to 232 MB in four runs | Narrow |

The large catalog has 5,000 tables and 100,000 columns. Typing happens in a file of 2,000 lines, 43 ms between keys, and leaves out the wait for the display (`DECISIONS.md` entry 17).

## Scrolling

One wheel event for each frame, on a display with 144 Hz:

| Part of a frame | Median | 95% | Worst |
| --- | --- | --- | --- |
| Drawing, by the app | 3.1 ms | 6.5 ms | 10.8 ms |
| Submitting, with the wait for the graphics system | 4.9 ms | 28.4 ms | 656 ms |

(The highest of four rounds.) The app's own part always fits into the 16.7 ms of 60 frames per second. The late frames wait after that. The likely reason is the video that played at the same time, which shares the graphics chip. That is not proven, so the target stays open.

**For the owner:** close other programs and run `scripts/measure/run.sh window`. It takes about two minutes. The line "frames later than 60 per second allow" should be 0 or close to it. If it is not, the graphics work of the grid needs a look.

## Risks on slower Macs

Typing and idle memory have little room. On an M1, expect typing to miss 8 ms at the 95th percentile. Nothing slower than the M3 Pro was measured.

Compared with M3 on the same day, typing became about 0.3 ms slower. The results pane came in between.

## The core needs no window

`crates/app/tests/headless/` is a front end that connects, runs a query and reads rows through `raptor-app` alone. It passes with a server in memory, which CI runs, and with MySQL 8.0, 8.4 and 9.7, which `scripts/db-tests.sh` runs. It holds MCP-1 to MCP-4: no window, a named actor, limits in each request, and results by handle.

No MCP crate, setting, menu item or dependency exists.

## Not done

- A comparison with DataGrip. It is optional and needs the owner.
- Dropped frames on a 60 Hz display, and on battery.
