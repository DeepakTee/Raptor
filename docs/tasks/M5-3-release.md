# M5-3: Release and docs

- **Depends on:** M5-1, M5-2
- **Owns:** `scripts/release/`, release CI, `README.md`, `EXTENDING.md`.

## Goal

Someone else can install, build, extend and trust Raptor.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: Security (SEC-4, SEC-5); Testing, CI and release. PRD: Built to extend; Milestone 5; Decisions for the owner.

## Build

- An app bundle and disk image built from a tag, with hardened runtime, signing and notarization. Keep credentials out of the repository.
- The minimum macOS version from the M0 report, an app icon, and a Help item that opens the releases page. No automatic updater.
- A README covering setup, building, known limits, and a plain statement that the schema cache, scratch files and closed tabs are stored unencrypted.
- `EXTENDING.md`: steps to add an engine, transport, introspection step and theme, checked against the code.
- Third-party license notices, including the font.
- A search of the whole Git history for company names, real hosts and secrets.

## Done when

- The signed app installs and opens on a clean Mac.
- Until the owner provides an Apple Developer membership, deliver an unsigned local build and leave the gate open.
- The M5 gate is filled in.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Publishing. The owner decides on license, trademark check and making the repository public.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
