# Later

What may come after version 1. Record ideas here; do not build them until the owner asks. When one is built, remove it here and add it to "What was done" in `docs/README.md`.

## Planned

- **MCP server**, so that AI clients can read the schema and capped query results, never write. The design is ready: `docs/TRD.md`, "Future MCP support". It starts after version 1 meets its success test, with a threat review first.

## Left out on purpose

These are the "Not in version 1" column of the Scope table in `docs/PRD.md`.

- Servers: MariaDB, MySQL 5.7, databases other than MySQL and PostgreSQL
- Connections: cloud IAM login, SSH one-time codes, JDBC URIs with several hosts
- Schema: a visual table designer, ER diagrams
- Editor: a SQL formatter, refactoring, AI features
- Results: editing cells, charts
- App: Windows, Linux, Intel Macs, plugins, sync, accounts, telemetry

## Ideas from building it

Nobody has decided on these.

- **Favorites for one engine:** remember which kind of database a favorite was written for, and offer it only there. Today all are offered everywhere (`DECISIONS.md` entry 137).
- **Tests that are missing:** macOS 15, VoiceOver, input methods such as Japanese, files on network drives, slower Macs, and displays with 60 Hz.
