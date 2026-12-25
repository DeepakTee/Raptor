# M3-2: File storage

- **Depends on:** M2 gate
- **Owns:** The scratch, document, session-state and lock modules of `crates/store/`.

## Goal

Never lose the user's text. This is the product's highest priority.

## Read first

`CLAUDE.md` and `DECISIONS.md` at the repository root, then these sections of `docs/PRD.md` and `docs/TRD.md`:

PRD: Tabs and .sql files. TRD: Files and persistence (FIL-1 to FIL-6); finding 13.

## Build

- Scratch files named `query-1.sql` and so on, a closed list kept for 30 days, and backups of unsaved changes to saved files.
- A safe write: resolve links, write a temporary file beside the target, copy permissions and extended attributes, flush on Save, then rename. If the folder is not writable, return a choice instead of writing in place.
- Save As that removes the scratch file only after the new file is safely written.
- Keep line endings and byte-order mark. Open invalid UTF-8 as read-only, with a way to convert a copy.
- Detect outside changes by content.
- Versioned session state with the previous copy kept, and a lock that lets a second launch signal the first.
- An autosave scheduler: 500 ms after typing stops, at least once a second while typing continues. Use a controllable clock in tests.

## Done when

- Failure tests stop at each step of a write (full disk, no permission, process killed) and always leave the old or the new content whole.
- Tests cover links, permissions, attributes, line endings and corrupt session state.
- A process killed during continuous writing loses at most 1 second.
- Format, `clippy`, tests, `cargo deny` and `scripts/check-arch.sh` pass.

## Out of scope

Tab behavior and dialogs (M3-4).

## Report

Built: scratch files, closed files, backups, safe saving, session state, the single-instance lock, the autosave rule, and also the settings file and theme files, which M3-1 needs.

- **Crash while typing** (a helper process types every 5 ms and is killed, 12 runs at different moments): lost 28 to 842 ms of typing, target at most 1 s. The file was whole every time.
- **Crash while saving** a 0.4 to 1.4 MB file again and again (12 kills after 8 to 24 saves): always one whole version.
- **Failure at each step** (make, copy metadata, write, flush, rename; disk full and no permission): old file unchanged, nothing left over. Also tested on a real full disk, a 4 MB disk image.
- Links, permissions, extended attributes and access lists survive. Rust's `fs::copy` drops access lists on macOS, so the system's `cp -p` copies the metadata.
- A damaged session file falls back to the one before.

For other tasks:

- `save` returns `ChangedOutside`, `FolderNotWritable` or `FileNotWritable`; the window must ask. Before `How::InPlace`, call `ScratchStore::back_up`, and remove a scratch file or backup only after `save` has succeeded.
- A `Document` with `converted` set opens read-only. Offer a copy.
- `Autosave` has no clock; the caller asks `due` and sets a timer.
- After a lost session, `ScratchStore::list` still finds every scratch file.

Not tested: network drives, iCloud folders, and a real power cut.
