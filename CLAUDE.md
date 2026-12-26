# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What Raptor is

A native macOS (Apple silicon only) SQL client for MySQL 8.0+ and PostgreSQL 9.0+, written in Rust. Its core bet is autocomplete good enough to replace DataGrip for daily query writing; speed is the second selling point. The first user is an engineer who writes MySQL at work every day. The goal is that nobody needs another client to write a query.

Version 1 covers connecting (direct and SSH), schema browsing, `.sql` tabs, autocomplete, running queries and reading results. It excludes other databases (PostgreSQL was added later, `DECISIONS.md` entry 120), cell editing, a SQL formatter, charts, plugins, telemetry, AI features and MCP. Many of these are planned for phase 2 (`docs/PRD-phase-2.md`): build one only as a task from `next-steps.md` whose "after" items are ticked. Put other ideas in `LATER.md`; do not build them.

When requirements conflict, choose in this order: never lose the user's work or data, correct suggestions, speed, looks, extra features.

## Documents

| File | Use |
| --- | --- |
| `docs/README.md` | **Read this first.** The big picture, what was done, what comes next, and which document to update when |
| `docs/PRD.md` | What to build and why: behavior, scope, milestones |
| `docs/TRD.md` | How to build it. Requirements have IDs (`ARC-1`, `CON-3`, `RUN-5`), which tasks cite |
| `docs/PRD-phase-2.md`, `docs/TRD-phase-2.md` | The same for what comes after version 1 (M6 to M14), approved and being built |
| `next-steps.md` | Checklist of what is done, in progress and next. Start here when asked to continue |
| `docs/tasks/README.md` | Task index, order, and which tasks can run in parallel |
| `docs/tasks/GATES.md` | Checks that must pass before the next milestone starts |
| `DECISIONS.md` | Choices made where the PRD and TRD are silent or disagree |
| `LATER.md` | Ideas that are not planned. Do not build them |
| `EXTENDING.md`, `docs/testing.md` | How to add an engine or a theme, and how to test |

The TRD wins on technical detail, the PRD on user-visible behavior and scope. `DECISIONS.md` overrides both where it says so.

## Working on a task

Each agent works on one document from `docs/tasks/`. If none was named, choose it using the rules in `next-steps.md`.

1. Read this file, `docs/README.md`, `DECISIONS.md`, the task, and the PRD/TRD sections the task lists.
2. Confirm that its dependencies are ticked in `next-steps.md`. If not, stop and say so. Mark the task `[~]` there.
3. Edit only the paths under "Owns". If another crate's public interface must change, make the smallest change, record it in `DECISIONS.md` and mention it in your report. Other agents may be working in parallel.
4. Commit in small steps with passing tests. When finished, fill in the task's `Report` section with measured numbers, including misses, then tick it in `next-steps.md`.

A change without a task document follows the same rules. **Update the documents in the same commit as the code**; "Keeping this true" in `docs/README.md` says which. Work that the documents do not describe is not finished.

Ask the owner before adding a feature, dropping a requirement or changing a fixed decision. When the documents are silent, choose the simpler option and append it to `DECISIONS.md`.

## Architecture

```
ui  ──▶ app ──▶ sql, catalog, db, store        cli ──▶ app
                sql, db, store ──▶ catalog      (no other links)
```

- `app` is a service with no UI dependency and the only entry point for front ends. Each action is a `Request` naming its actor, passes one policy gate, and returns a `JobId`; results arrive as events. The window and the CLI both use it, and MCP will after version 1.
- `sql` (lexer, splitter, parser, scope, completion, classification) and `catalog` (immutable schema snapshot) are pure: no UI, Tokio, network or MySQL driver. Completion is a function of text, cursor and snapshot.
- `db` owns Tokio, `mysql_async`, a small PostgreSQL client and SSH behind the `Engine`, `Session` and `Transport` traits. `store` owns files, profiles, cache and Keychain.
- `ui` draws state and sends commands. It holds no business rules. Only its two wrapper modules may import the `gpui-kit` editor and table types (UI-1).
- MySQL types, error codes and `information_schema` queries stay in the MySQL modules of `db` and `sql`, and PostgreSQL's in theirs. The parser and completion in `sql/src/query` serve both. `ui` and `app` ask for capabilities and never check for an engine by name.
- The main thread never blocks, parses SQL, or touches disk or network. Background work crosses over only by message, and stale results are dropped by document version.

## Rules that are easy to break

- Never use a Unix socket for an SSH tunnel: `mysql_async` silently skips TLS on one (CON-1 to CON-3).
- An abandoned result is still drained by the driver. At the memory cap, send `KILL QUERY`, then drain (RUN-5).
- Never re-run a statement automatically, even after a reconnect (RUN-7).
- `StatementKind::Unknown` counts as a write (API-2).
- Exact numbers travel as text, never floating point (API-4).
- Never log SQL text, values, hosts, user names or secrets (SEC-2).
- Do not copy, port or depend on Zed's GPL crates (`editor`, `text`, `rope`, `language`). `gpui` and `sum_tree` are Apache-2.0 and fine.
- The repository will be public: no company names, real hosts, schemas or data. Use only local test databases, never the owner's work servers.
- Every color comes from a theme file. No color literals in `ui`.

## Commands

Put rustup's `cargo` first in `PATH`. `gpui` does not build with Homebrew's Rust 1.92 (`DECISIONS.md` entry 12):

```bash
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"   # fish: fish_add_path /opt/homebrew/opt/rustup/bin
```

```bash
cargo build --workspace
cargo run -p raptor-ui                       # the app
cargo run -p raptor-cli -- --help            # command-line front end
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                       # everything except database tests
cargo test -p raptor-sql some_test_name      # one test
cargo deny check
scripts/check.sh                             # format, architecture, documents, clippy, tests and cargo deny together
scripts/check-arch.sh                        # forbidden crate links and color literals
scripts/check-docs.sh                        # broken links and decision numbers in the documents
scripts/db-tests.sh                          # MySQL and SSH containers; needs Docker (from M2-1)
```

Dependency versions are pinned exactly in the TRD ("Pinned stack"). `gpui-kit` pins `gpui`, so upgrade them together and only between milestones.
