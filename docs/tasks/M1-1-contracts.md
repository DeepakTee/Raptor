# M1-1: Core contracts

- **Depends on:** M0 gate
- **Owns:** Public interfaces and empty modules in `catalog`, `sql`, `db` and `app`.

## Goal

Settle the shared types so later tasks can run in parallel without colliding.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: System architecture; Core contracts; Concurrency; Catalog and introspection; Completion engine; What version 1 must have ready. PRD: Built to extend.

## Build

- `catalog`: ids, object kinds, columns, keys, load stages, server settings, extra-detail map, snapshot read interface, and the delta type that introspection returns.
- `sql`: the `Language` trait, positioned tokens, statement spans, statement kinds, completion request, item and list, and diagnostics. The request carries document version, catalog version, server version, recent items and a cancellation check.
- `db`: `Engine`, `Session`, `Canceller`, `Transport`, `Route`, capabilities, limits, row batches and errors typed by stage (API-1, API-3).
- `app`: actor, request, command, limits, job ids, events and the `Service` trait. All plain, serializable data; exact numbers as text (API-4).
- One module per later task, so M1-2, M1-3, M1-5 and M1-7 edit different files.

## Done when

- The workspace compiles, every public type has a short doc comment, and serialization round-trip tests pass for requests and events.
- Changes from the TRD's starting signatures are recorded in `DECISIONS.md`.
- A second engine or front end can be sketched against the traits without naming MySQL or `gpui`.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Behavior, and any interface without a use in version 1.

## Report

**Built (25 Dec 2026):** the public types and traits of `catalog`, `sql`, `db` and `app`, all with doc comments (`missing_docs` is now a warning, so CI rejects gaps). `sql/src/mysql/` has one empty module per later task.

**Tests:** 13. `crates/db/tests/second_engine.rs` implements an engine and a transport without naming MySQL. `crates/app/tests/second_front_end.rs` implements a front end with no window, and checks that every command and event survives serialization. Three tests check that `Debug` output leaks nothing.

**For other tasks:**

- Changes from the TRD's signatures are in `DECISIONS.md` entry 18.
- `CatalogSnapshot` has only `version` and `settings` until M1-2 adds the lookups.
- `CompletionRequest` borrows its text and carries a cancellation closure, so it is not serializable. `Command::Complete` is the serializable form.
- `Limits` lives in `db` and is re-exported by `app`.
- `Command::Connect` takes a profile only. Connecting from a JDBC URI is left to M2-7.
