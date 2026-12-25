# M1-2: Catalog

- **Depends on:** M1-1
- **Owns:** `crates/catalog/`, except interface changes agreed in M1-1.

## Goal

A compact, immutable schema snapshot that is fast to search and cheap to replace.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

TRD: Catalog and introspection (CAT-1 to CAT-6); CNC-1; PRF-3. PRD: Introspection; Required test cases (schemas).

## Build

- Interned names, flat arrays, and per-schema parts so that refreshing one schema shares the rest.
- Indexes for exact name, sorted prefix and word start (`cid` finds `customer_id`).
- Lookups for columns, primary and foreign keys in both directions and across schemas, enum values, routines and indexes.
- Name comparison that follows `lower_case_table_names`.
- A builder that applies deltas, and an atomic-swap holder whose readers never wait.
- Test support behind a feature: the PRD's `shop` and `billing` schemas, and a fixed-seed generator for 5,000 tables and 100,000 columns.

## Done when

- Unit and property tests compare every index with a simple linear search.
- A test proves unchanged schema parts are shared after a refresh.
- Lookup time and memory for the large catalog are reported.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Disk cache (M2-2) and loading from a server (M2-6).

## Report

**Built (25 Dec 2026):** snapshot, three name indexes, delta builder, atomic-swap holder (`Catalog`), views for reading, and the `test-support` feature. Property tests compare every index with a linear search. Sharing is proven by comparing the addresses of names in unchanged schemas.

**Measured** on an M3 Pro, release build, 5,000 tables and 100,000 columns in 5 schemas (4,000 tables in the largest). Repeat with `cargo run --release -p raptor-catalog --features test-support --example measure_catalog`.

| What | Median | p95 |
| --- | --- | --- |
| Table by name | 0.12 us | 0.17 us |
| Tables by prefix (105 found) | 0.21 us | 0.21 us |
| Tables by word start (247 found) | 0.29 ms | 0.30 ms |
| Columns by prefix (1,833 found) | 1.4 us | 1.6 us |
| Columns by word start (1,448 found) | 1.04 ms | 1.05 ms |
| Foreign keys to a table | 0.96 us | 1.04 us |
| Refresh of a 250-table schema | 3.1 ms | 3.2 ms |

Memory: 7.5 MB, against 23.0 MB for the plain definitions. Building the whole catalog takes 59 ms.

**For other tasks:**

- Word-start search over every column of a 4,000-table schema takes about 1 ms. Completion should search the columns in scope first and rarely needs the whole schema.
- `SchemaView::stage` says whether empty columns mean "none" or "not loaded".
- `match_name` grades a match as exact, prefix, word start or fuzzy, for ranking. Fuzzy has no index.
- `SchemaView::def` returns what `SchemaChange::Structure` takes, for the disk cache (M2-2).
- `Catalog::apply` builds on the calling thread. Call it from a background thread.
- The generated names have few distinct words, so real schemas may take more memory.
