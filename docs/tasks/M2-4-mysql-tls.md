# M2-4: MySQL sessions and TLS

- **Depends on:** M2-1
- **Owns:** The MySQL engine module of `crates/db/`, and the direct transport.

## Goal

A MySQL session that is verified when it claims to be, and usable for introspection.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: Core contracts (API-1, API-3); Connections, TLS and SSH (CON-1, CON-2, CON-6 to CON-9); Risks. PRD: Connections and credentials; Sessions.

## Build

- Implement `Engine` and `Session` over `mysql_async`, on a two-worker Tokio runtime owned by `db`.
- Three TLS modes. After the handshake, check that TLS is really active and fail if it is not. Verify `Route`'s real host name, not the dialed address.
- Read connection id, version, `sql_mode` and `lower_case_table_names` after login.
- Set the session read-only when asked.
- Send one statement per call. Never register a `LOCAL INFILE` handler.
- Basic statement running that streams rows, enough for introspection. Full cancel, limits and drain are M4-1.
- Return the server's error code and text with its stage; detect lost connections and never retry a statement.

## Done when

- Tests pass on 8.0, 8.4 and 9.7, including servers without TLS and with the wrong certificate. Both must be refused in verify mode.
- A server's `LOCAL INFILE` request reads nothing.
- The report says whether `rustls` trusts certificates installed in the Keychain.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

SSH (M2-5) and schema queries (M2-6).

## Report

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
