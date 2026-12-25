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

Built: `scripts/release/build.sh` makes `Raptor.app` and a disk image, with an icon, the hardened runtime and the licenses of 3rd-party software. It signs and notarizes when it is given an identity. `.github/workflows/release.yml` does this for a tag, and without a certificate it builds an image signed ad hoc (`DECISIONS.md` entry 144). Either goes into a draft release. Also `README.md`, `EXTENDING.md` and the Help item.

Checked: the app from the disk image starts on the owner's Mac (macOS 26.5.1) with an empty home folder. Program 35 MB, disk image 16 MB. It contains no path of the Mac that built it.

History search over all 28 commits: no secrets, tokens, private keys, company names or real hosts. **Every commit carries the owner's personal email address**, which becomes public with the repository.

Open, and needs the owner:

- A Developer ID certificate. Until then the app is signed ad hoc, and other Macs block it until the user allows it. Signing, notarizing and the release workflow have never run.
- A clean Mac, and one with macOS 15.
- The license, the app's identifier (`DECISIONS.md` entry 107) and whether the email address stays in the history.
