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

**Built (25 Dec 2026):** `mysql::MySqlEngine` and its session, `Direct`, and the two-thread runtime (`spawn`, `block_on`, `sleep`, `timeout`).

**Checked** on 8.0, 8.4 and 9.7: verified login, settings, exact values, several results, lost connections and errors. In verify mode, a server without TLS, one with a certificate for another host and one with an unknown authority are all refused. `LOAD DATA LOCAL INFILE` reads nothing.

**Does `rustls` trust certificates in the Keychain? No.** The driver uses the public authorities built into it, plus the profile's CA file. A company's own authority must be given as a file, and the error message says so.

**For other tasks:**

- Call the async functions of `db` from work started with `raptor_db::spawn`. `app` needs no Tokio of its own.
- `Session` gained `server()`, `ping()` and `close()`. `ConnectSpec` gained `time_zone`.
- After `LOCAL INFILE`, the driver stops halfway through the exchange, so the session is closed.
- `canceller()` and `Limits` do nothing until M4-1. `introspect` returns only the settings until M2-6.
