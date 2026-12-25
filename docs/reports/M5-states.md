# M5: every state in both themes

Drawn on 25 Dec 2026 without a screen, with a server that exists only in memory:

```bash
cargo run -p raptor-ui --example states -- draw FOLDER      # these pictures
cargo run -p raptor-ui --example states -- open query-error # one state in a window, to try
cargo run -p raptor-ui --example states -- list             # the names
```

**For the owner:** please look at these and write comments below. None have been given yet.

| State | Action it offers |
| --- | --- |
| [First launch](#first-launch) | New Connection |
| [Connecting](#connecting) | Stop |
| [Connection failed](#connection-failed) | Try Again, Edit Connection |
| [Schema loading](#schema-loading) | Stop. The editor and queries work already |
| [Stale schema](#stale-schema) | Refresh Schema |
| [Query running](#query-running) | Cancel |
| [No rows](#no-rows) | Back to the Query |
| [Limited result](#limited-result) | Load All Rows… |
| [Query error](#query-error) | Show in Query. The place is underlined |
| [Connection lost](#connection-lost) | Show in Query. The next run opens a new connection |

## First launch

| Light | Dark |
| --- | --- |
| ![First launch, light](images/states/first-launch-light.png) | ![First launch, dark](images/states/first-launch-dark.png) |

## Connecting

| Light | Dark |
| --- | --- |
| ![Connecting, light](images/states/connecting-light.png) | ![Connecting, dark](images/states/connecting-dark.png) |

## Connection failed

| Light | Dark |
| --- | --- |
| ![Connection failed, light](images/states/connection-failed-light.png) | ![Connection failed, dark](images/states/connection-failed-dark.png) |

## Schema loading

| Light | Dark |
| --- | --- |
| ![Schema loading, light](images/states/schema-loading-light.png) | ![Schema loading, dark](images/states/schema-loading-dark.png) |

## Stale schema

| Light | Dark |
| --- | --- |
| ![Stale schema, light](images/states/stale-schema-light.png) | ![Stale schema, dark](images/states/stale-schema-dark.png) |

## Query running

| Light | Dark |
| --- | --- |
| ![Query running, light](images/states/query-running-light.png) | ![Query running, dark](images/states/query-running-dark.png) |

## No rows

| Light | Dark |
| --- | --- |
| ![No rows, light](images/states/no-rows-light.png) | ![No rows, dark](images/states/no-rows-dark.png) |

## Limited result

| Light | Dark |
| --- | --- |
| ![Limited result, light](images/states/limited-result-light.png) | ![Limited result, dark](images/states/limited-result-dark.png) |

## Query error

| Light | Dark |
| --- | --- |
| ![Query error, light](images/states/query-error-light.png) | ![Query error, dark](images/states/query-error-dark.png) |

## Connection lost

| Light | Dark |
| --- | --- |
| ![Connection lost, light](images/states/connection-lost-light.png) | ![Connection lost, dark](images/states/connection-lost-dark.png) |

## Checked against the PRD's visual rules

| Rule | Result |
| --- | --- |
| Rows of 28 px, corners of 6 px, 13 and 14 px text | One constant or setting each, used everywhere |
| Text contrast of 4.5:1 | A unit test checks every text color on every background it appears on, so CI runs it. It found faint text on the tinted status bar, now fixed |
| No animation longer than 120 ms, none on scrolling | There is none at all. The kit's scrollbars faded for 300 to 500 ms, now switched off |
| Everything by keyboard, with visible focus | A test finds every action in the palette from the editor, the tree or the results. Tab reaches the buttons. After a button with the focus disappears, the editor gets it; before, shortcuts stopped working |

Not checked: VoiceOver, and how the window looks on a display that is not Retina.

## Comments of the owner

_None yet._
