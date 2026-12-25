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

**Built (25 Dec 2026):** `Folders`, `ProfileStore` (TOML), `Keychain` and `MemorySecrets` behind `SecretStore`, `CacheStore`, `RecentStore`, `Log` and `record_crashes`.

**Measured** on an M3 Pro, release build, 5,000 tables with 100,000 columns: loading the cache takes 69 ms (median), 72 ms (p95), 80 ms at worst, against a target of 200 ms. Saving takes 30 ms. The file has 4.4 MB. Repeat with `cargo run --release -p raptor-store --example measure_cache`.

**How secrets stay out:** a profile has no field for one. The log accepts only texts from the source code, and numbers. A crash report has the place in the code but not the panic's text. Tests plant marker values in errors, `Debug` output and a panic. `M2-8` searches all files of a running app.

**Manual check of the real Keychain** (not run by the agent, because it changes the owner's Keychain): `cargo test -p raptor-store -- --ignored keychain`. It adds, reads, changes and deletes entries of the service "Raptor test".

**For other tasks:**

- Everything here blocks. Call it from a background thread.
- A profiles file that makes no sense, or comes from a newer version, is an error and is never overwritten. Show the message.
- `SecretError::Unavailable` means: ask, then use `MemorySecrets`.
- Change `VERSION` in `cache.rs` whenever a catalog type changes.
