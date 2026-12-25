# M1-6: App service and command-line tool

- **Depends on:** M1-2
- **Owns:** `crates/app/`, `crates/cli/`.

## Goal

The first working slice of the service every front end uses.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: ARC-2, ARC-3, ARC-5; Core contracts; Concurrency (CNC-2, CNC-3, CNC-6); MCP-1 to MCP-4. PRD: Milestone 1.

## Build

- The service: submit, job ids, event stream, a background pool, cancellation, and a panic in a job reported as an error event.
- The policy gate as one function that every command passes. For now it allows completion and catalog reads for both actors.
- A completion command that drops results for an outdated document and cancels older requests.
- `raptor-cli complete --catalog shop 'SELECT c.| FROM customers c'`, printing suggestions with type and owner, plus a machine-readable output option.
- Until M1-7 lands, test with a stub `Language`.

## Done when

- Tests cover stale results, cancellation and a panicking job.
- The CLI depends only on `app`, and `check-arch.sh` passes.
- After M1-7 merges, the CLI returns the PRD's result for five of its cases. If M1-7 is not merged, say this check remains; M1-8 completes it.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Connections, files and tabs.

## Report

**Built (25 Dec 2026):** `LocalService`, the real `Service`: job ids, event streams, a completion pool of two threads, cancellation, and a panic turned into an error event that quotes nothing. `policy::check` is the one gate. It allows completion, `Describe` and `Cancel` for both actors and refuses the rest with the new `Refusal::NotAllowed`; each later task opens what it builds. `raptor-cli complete` prints a table or, with `--json`, the `CompletionList`.

**Tests:** a newer completion cancels the older one of the same actor, cancelling running and ended jobs, five panics in a row on two threads, `Describe`, the gate, and streams that end with the service.

**Remaining:** the CLI's result for five PRD cases needs M1-7. M1-8 completes it.

**For other tasks:**

- `Setup::dialect` builds the language from the server's settings. Tests put a stub there.
- `LocalService::catalog` gives a front end in the same process the snapshot itself. It is not part of the `Service` trait, whose requests and events stay plain data.
- The `samples` feature of `raptor-app` turns on the sample catalogs. Only the CLI and tests use it.
- Subscribe with `events()` before `submit`: events can arrive before `submit` returns.
- `raptor-cli` now depends on `serde_json`, which moved out of the "tests only" list.
