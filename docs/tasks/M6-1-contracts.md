# M6-1: Contracts

- **Depends on:** M5 tasks, but not its gate (`DECISIONS.md` entry 147)
- **Owns:** `crates/store/src/favorites.rs`, and the favorites in `crates/app/` and `crates/ui/`.

## Goal

Favorites that belong to one kind of database.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD-phase-2.md` and `docs/TRD-phase-2.md`:

PRD: Favorites for one engine. TRD: Changes to shared contracts; FAV-1 to FAV-3.

## Build

- An optional `engine` in a favorite. Missing means all databases.
- `app` leaves out favorites of other engines before completion.
- A choice in the form, which starts with the kind of the tab's connection, and the kind in the list.
- The other shared contracts come with the task that uses them (`DECISIONS.md` entry 151).

## Done when

- Files of version 1 load and keep their meaning.
- An alias is offered only for its kind of database, and stays unique across all of them.
- `scripts/check.sh` passes, and so do the lab tests of what was touched.

## Out of scope

The other features of M6.

## Report

Built on 26 Dec 2026.

- `Favorite::engine` is optional and holds the name that profiles save. The file's version stays.
- `app` filters before completion. The alias check still looks at all favorites.
- The form has a row of choices, "For". A kind that this version does not know stays selected and is kept.
- A tab without a connection is offered every favorite (`DECISIONS.md` entry 152).

Tested in `store`, through the service with MySQL and PostgreSQL profiles, and through the window. No server is involved, so the lab was not run.
