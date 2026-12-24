# M2-5: SSH tunnel

- **Depends on:** M2-1
- **Owns:** The SSH transport module of `crates/db/`.

## Goal

A shared tunnel that never weakens the database connection.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: finding 1; Connections, TLS and SSH (CON-2 to CON-5). PRD: SSH tunnel.

## Build

- `Transport` over `russh`, with key file, agent or password login. Never copy the key file.
- Read `~/.ssh/config` for `HostName`, `User`, `Port`, `IdentityFile` and one `ProxyJump`. Say which other settings are ignored.
- Check host keys before any login attempt, including on the jump host. An unknown key returns its fingerprint for the user to approve; a changed key is refused with no way to continue.
- One random port on `127.0.0.1` per profile, open until the last session closes. Forward each connection over its own channel. Never use a Unix socket and never save the port.
- Resolve the database host from the SSH server. Return a `Route` with both the local address and the real host name.
- Keepalives, and closing on sleep, quit or SSH failure. Expose a call for sleep and quit that `app` can use.
- Separate errors for reaching SSH, SSH login and reaching the database.

## Done when

- Lab tests cover each login method, jump host, unknown and changed keys, sharing, and closing with the last session.
- A test confirms the port is not reachable from another interface.
- Tests use a temporary SSH folder and never touch the real `~/.ssh`.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

SSH one-time codes.

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
