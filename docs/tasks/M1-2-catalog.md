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

_Fill in when finished: what was built, measured numbers, anything skipped or untested, and interface changes other tasks need to know about._
