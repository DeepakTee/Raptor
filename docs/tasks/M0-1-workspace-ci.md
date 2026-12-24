# M0-1: Workspace and CI

- **Depends on:** nothing
- **Owns:** Everything at the repository root except `docs/`, plus skeleton crates in `crates/`.

## Goal

A buildable, empty workspace whose checks enforce the architecture from the first commit.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Architecture and stack (Rules, Learning from Zed). TRD: System architecture; Security (SEC-6); Testing, CI and release.

## Build

- Run `git init` if the folder is not yet a repository. Do not create a remote or push: the license is undecided.
- Create library crates `ui`, `app`, `sql`, `catalog`, `db`, `store` and binary crate `cli`, named `raptor-*`. `ui` also builds the app binary. Put the product name in one constant that both front ends can reach.
- Pin the TRD's stack exactly in workspace dependencies and commit `Cargo.lock`. `mysql_async` uses `rustls` with default features off. Check features and licenses against the published crates, not memory.
- Record the Rust version. The highest any pinned crate declares is 1.91; this Mac has 1.92 from Homebrew, without `rustup`.
- Write `scripts/check-arch.sh`: allow only the ARC-1 links (plus `cli` to `app`), fail if `app` reaches `gpui`, or if `sql` or `catalog` reach Tokio, `gpui` or `mysql_async`, including indirectly. Reject color literals in `crates/ui`.
- Configure `cargo deny` for licenses, advisories and sources. Allow MPL-2.0 explicitly; reject GPL.
- Write GitHub Actions for the hosted jobs in the TRD's table: checks on Apple silicon macOS, supply chain daily on Linux. Leave clear places for the fuzzing and instruction-count jobs (M1-8). Never configure a self-hosted runner for the public repository.

## Done when

- Every command in `CLAUDE.md` except `scripts/db-tests.sh` works; remove its "no code yet" note.
- A deliberately forbidden dependency makes `check-arch.sh` fail. Show this in the report, then revert it.
- CI files are valid, and the report says clearly that they have not run on GitHub.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Any product code.

## Report

**Built (24 Dec 2026):** seven crates with the ARC-1 links, the pinned stack, `Cargo.lock`, `scripts/check-arch.sh`, `deny.toml` and two GitHub Actions workflows. `scripts/check.sh` runs every local check. The product name is `raptor_app::PRODUCT_NAME`.

**Found:**

- The TRD's Rust claim is wrong. `gpui_util` 0.3.0 does not compile on 1.92 and declares no minimum. The workspace now uses 1.100.1 through `rustup`, which must come first in `PATH` (`DECISIONS.md` entry 12). Older versions between 1.92 and 1.100 were not tried.
- Full Xcode is not needed: `gpui-kit` 1.1.0 turns on runtime shaders.
- The dependency tree for Apple silicon has about 595 crates. No GPL. MPL-2.0 covers `cbindgen` (twice) and `option-ext`. `notify` uses CC0-1.0 and `webpki-roots` uses CDLA-Permissive-2.0; both are on the allowed list.

**Measured (M3 Pro, 36 GB, macOS 26.5.1):** clean debug build 69 s.

**Architecture check, shown failing.** With `mysql_async` and `raptor-db` added to `sql`, and a color in `ui`, it exited 1. Both changes were then reverted:

```text
error: raptor-sql -> raptor-db: link not allowed (ARC-1)
error: raptor-sql reaches a forbidden crate: raptor-sql -> mysql_async (ARC-2)
error: raptor-sql reaches a forbidden crate: raptor-sql -> mysql_async -> tokio (ARC-2)
error: raptor-sql reaches a forbidden crate: raptor-sql -> raptor-db -> russh (ARC-2)
error: raptor-sql reaches a forbidden crate: raptor-sql -> mysql_async -> tokio -> mio (ARC-2)
error: crates/ui/src/lib.rs:8: color literal (UI-6): pub fn bad() { ... rgb(0xff0000) ... }
```

**Untested:** the workflows parse as YAML but **have never run on GitHub**. There is no remote. The color check is a text search and can miss unusual spellings.

**For other tasks:** `use some_crate as _;` lines keep the pinned stack linked. Remove each one when the crate is really used.
