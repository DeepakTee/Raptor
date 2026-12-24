# M2-2: Profiles, Keychain and cache

- **Depends on:** M1 gate
- **Owns:** The profile, secret, cache, paths and logging modules of `crates/store/`.

## Goal

Save connections and schemas safely, with secrets only in the Keychain.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Connections and credentials; Cache and refresh. TRD: Files and persistence (formats table); the disk-cache paragraph under Catalog; SEC-1, SEC-2, SEC-4; MCP-5.

## Build

- Versioned TOML profiles with every PRD field, engine, transport, idle limit and "do not cache schema". Keep unknown fields when rewriting, and upgrade old versions.
- Database and SSH secrets through `keyring`, in a type that hides and clears itself. If the Keychain is unavailable, return a typed result so the app can ask per session.
- One binary cache file per profile with version and checksum. A mismatch deletes the file and never blocks opening.
- Recently accepted completions per profile, holding object names only.
- App folders and files readable only by the owner, and atomic replacement of our own files.
- Logging limited to an allowed list of fields.

## Done when

- Tests cover unknown fields, upgrades, truncated and corrupt caches, and file permissions.
- Planted secrets appear in no file, log or debug output.
- The large catalog's cache load is measured against 200 ms.
- Automated tests use a fake secret store; one manual Keychain check is described.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

User `.sql` files (M3-2).

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
