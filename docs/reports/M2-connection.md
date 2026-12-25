# M2 connection failures

25 December 2026. MacBook Pro, M3 Pro, 36 GB, macOS 26.5.1, Rust 1.100.1. Servers: MySQL 8.0, 8.4 and 9.7 and OpenSSH in Docker, see `docs/testing.md`.

**Verdict: every case passes, and every target is met.** The task asks for a reviewer that did not build the connection layer. The same agent did both, so a second look by someone else is still worth having.

## What was attacked

`crates/app/tests/connection_failures/` acts as a front end would, through the service only.

| Case | Result |
| --- | --- |
| Server without TLS, directly and through a tunnel | Refused |
| Certificate for another host, directly and through a tunnel | Refused |
| Certificate that is good for the tunnel's end (`127.0.0.1`) but not for the real host | Refused |
| Changed SSH key, on the first connection and when reconnecting | Refused, without a question |
| Unknown SSH key that the user does not trust | No login, and nothing written to `known_hosts` |
| Password search in captured traffic behind the tunnel, with TLS off | Not found. The capture does show the user name and queries |
| Line cut at 30 points during login and loading, on each version | Always an error, never a hang. The old schema stays, marked as stale |
| Server or SSH server that goes silent | An error within the profile's time limit |
| SSH connection cut, or the Mac about to sleep | The next use opens another tunnel |
| User with few privileges; lower-case names | Works, and shows less |
| 13 kinds of wrong settings | Each names the right step and says what to do |
| Markers planted as passwords, passphrase, host, user and SQL | No secret and no SQL in any file. Host and user only in `profiles.toml` |

## Does each test notice?

Each protection was removed in a copy of the code, and the tests were run again.

| Removed | Test |
| --- | --- |
| Checking the real host behind a tunnel (CON-2) | Fails |
| Checking the certificate | Fails |
| TLS in the driver, with our own check still there (CON-1) | Fails: our check refuses, with another message |
| TLS in the driver and our own check | Fails |
| Refusing a changed SSH key (CON-5) | Fails |
| Asking about an unknown SSH key | Fails |
| Binding the tunnel only to `127.0.0.1` (CON-4) | Fails |
| Keeping error texts out of the log (SEC-2) | Fails |
| Keeping secrets out of files (SEC-1) | Fails |

The first of these passed unnoticed at the start, so the third case in the table above was added. Turning on the driver's option to skip only the host name has no effect: the driver looks for a text that the TLS library no longer writes.

The test for a password in clear has no such proof. The driver refuses to send one, and that cannot be turned off here. What the test proves is that the capture sees readable traffic.

## Found and fixed

- A server that went silent blocked the background loader for good. A check of the connection now has a time limit, and cancelling works while a schema is being read.
- Two commands sent one after the other could run in the wrong order, such as saving a profile and connecting it. Commands now run in order.
- "Entity not found" for a missing CA file, and an unclear message for an unknown user, now say what to do.

## Measurements

5,000 tables with 100,000 columns, release build.

| Measure | Result | Target |
| --- | --- | --- |
| Load the cached catalog | 69 ms median, 77 ms worst | 200 ms |
| From `Connect` to usable names, from the cache | 127 ms | |
| From `Connect` to usable names, first time | 66 ms | |
| Everything loaded | 0.5 to 0.6 s | |
| Introspection, app time only | about 130 ms, 160 ms worst | 1 s |
| Idle memory, whole process | 45 MB first time, 51 and 75 MB when connecting again in the same process | 250 MB |

The memory is without a window, which M5-2 measures again.

Repeat with the examples `measure_connection` (`raptor-app`), `measure_introspection` (`raptor-db`) and `measure_cache` (`raptor-store`).

## Not tested

macOS 15, the real Keychain, servers outside Docker, and connections through a proxy or VPN.
