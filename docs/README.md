# Raptor: the overview

Start here. This page says what Raptor is, what exists, what comes next, and where everything else is written. It links to details instead of repeating them.

## The big picture

Raptor is a native SQL client for Macs with Apple silicon, written in Rust, for MySQL 8.0 and later and PostgreSQL 9.0 and later. It bets on autocomplete good enough to replace DataGrip for daily query writing. Speed comes second.

The first user is its owner, an engineer who writes MySQL at work. The goal is that nobody needs another client to write a query.

When goals conflict: never lose the user's work or data, then correct suggestions, speed, looks, extra features.

How it is built, in short:

- `ui` (the window) and `cli` send commands to `app`, a service without a window. One gate in `app` decides what may run, and results come back as events.
- `app` uses `sql` (parsing and completion), `catalog` (the schema in memory), `db` (sessions, SSH, both databases) and `store` (files, Keychain).
- `sql` and `catalog` are pure. What differs between databases stays in the MySQL and PostgreSQL modules of `db` and `sql`.

The rules are in [CLAUDE.md](../CLAUDE.md) and the reasons in the [TRD](TRD.md).

## Where it stands

Everything planned for version 1 is built. The last gate, M5, is open because of two things that need the owner:

- a signed app, which needs an Apple Developer membership and a clean Mac
- the scrolling target, which needs a measurement on a quiet Mac

[next-steps.md](../next-steps.md) has the exact state.

## What was done

| Part | What it brought | Details |
| --- | --- | --- |
| M0 | Workspace, checks, and a trial of the editor and grid | [Report](reports/M0-ui-trial.md) |
| M1 | Completion for MySQL: catalog, lexer, parser, ranking, fuzzing | [Report](reports/M1-performance.md) |
| M2 | Connections with TLS and SSH, introspection, Keychain, schema cache | [Report](reports/M2-connection.md) |
| M3 | The window, editor, tabs, session restore, connection form, schema tree | [Tasks](tasks/README.md) |
| M4 | Running, cancelling, limits, results, copying, CSV export | [Tasks](tasks/README.md) |
| M5 | All states, accessibility, measurements, the release build | [States](reports/M5-states.md), [performance](reports/M5-performance.md) |
| After M5 | Query history, and copying in a format to choose | [Decisions](../DECISIONS.md) 111 to 119 |
| After M5 | PostgreSQL, from sessions to completion | Decisions 120 to 132, 140 |
| After M5 | Sixteen well-known themes and a choice of font | Decisions 133 and 134 |
| After M5 | Favorite queries, inserted by typing an alias | Decisions 135 to 139 |
| M6 | Favorites for one kind of database, values for placeholders, the plan of a statement, finding and filtering in results, and go to definition. Its [gate](tasks/GATES.md) has passed | [Tasks](tasks/README.md), decisions 152 to 185 |
| M7 | Export in every format, pinned results, and following foreign keys | [Tasks](tasks/README.md), decisions 186 to 199 |
| After M7 | Fixes from a review of the whole code | Decisions 202 to 208 |

Each task document in [tasks](tasks/README.md) ends with a report of what was built and measured. Work after M5 has no task documents: its record is the decisions and the Git history.

## What comes next

- **Now:** the open items in [next-steps.md](../next-steps.md), most of them the owner's.
- **Phase 2:** milestones M6 to M14, from query parameters and explain to MCP, cell editing and AI. The owner has approved it. M6 and M7 are built, and M8 comes next: [PRD](PRD-phase-2.md), [TRD](TRD-phase-2.md).
- **Not planned:** [LATER.md](../LATER.md). Nothing in it is built until the owner asks.

## Where to look

| Question | Document |
| --- | --- |
| How do I work in this repository? | [CLAUDE.md](../CLAUDE.md) |
| What is done, and what is next? | [next-steps.md](../next-steps.md) |
| What should it do? | [PRD.md](PRD.md) |
| How must it be built? | [TRD.md](TRD.md) |
| What comes after version 1, and how? | [PRD-phase-2.md](PRD-phase-2.md), [TRD-phase-2.md](TRD-phase-2.md) |
| Why is it like this? | [DECISIONS.md](../DECISIONS.md) |
| What may come later? | [LATER.md](../LATER.md) |
| How do I add a database, a way to connect or a theme? | [EXTENDING.md](../EXTENDING.md), [themes](themes/README.md) |
| How do I test it? | [testing.md](testing.md) |
| How does somebody build and use it? | [README.md](../README.md) |

If two documents disagree, `DECISIONS.md` wins, then the TRD on technical detail and the PRD on behavior. Correct the one that is wrong.

## Keeping this true

A change is finished only when the documents describe it. Do this in the same commit:

| If you | Then update |
| --- | --- |
| Finish, start or block something | `next-steps.md`, and the task's report if it has one |
| Add or change what the user sees | `PRD.md`, and `README.md` for features, shortcuts and limits |
| Change a contract, a file format, a pinned version or a security rule | `TRD.md` |
| Choose something the documents do not settle | `DECISIONS.md`, as a new entry at the end of the entries |
| Reverse an older decision | A new entry that names the old one. Leave the old one as it is |
| Put an idea off | `LATER.md` |
| Finish a feature or a milestone | "What was done" on this page |

`scripts/check-docs.sh`, part of `scripts/check.sh`, finds broken links and wrong decision numbers. It cannot tell whether a sentence is still true, so read what you touch.
