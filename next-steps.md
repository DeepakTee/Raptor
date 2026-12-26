# Next steps

The single record of what is done. For the big picture, read [docs/README.md](docs/README.md) first. If asked to "continue", start here.

1. If a task is marked `[~]`, check its branch and `Report` section. Resume it only if no other agent is working on it.
2. Otherwise take the first `[ ]` item in the current milestone whose "after" items are all `[x]`. Never pass an unticked gate; phase 2 has its own rule, given there.
3. Mark it `[~]`, then follow "Working on a task" in `CLAUDE.md`.
4. Mark it `[x]` only when every "Done when" check in its document passes. If blocked, leave it `[~]` and add the reason on the line below.

`[ ]` not started · `[~]` in progress or blocked · `[x]` done

## Planning

- [x] PRD and TRD saved, and the owner's answers applied
- [x] `CLAUDE.md`, `DECISIONS.md`, task documents and gates written

## M0: foundation and UI trial

- [x] [M0-1: Workspace and CI](docs/tasks/M0-1-workspace-ci.md)
- [x] [M0-2: UI trial](docs/tasks/M0-2-ui-trial.md) (after M0-1)
- [x] **M0 gate** passes, see [GATES.md](docs/tasks/GATES.md)

## M1: completion engine

- [x] [M1-1: Core contracts](docs/tasks/M1-1-contracts.md) (after M0 gate)
- [x] [M1-2: Catalog](docs/tasks/M1-2-catalog.md) (after M1-1)
- [x] [M1-3: Lexer, splitter and classifier](docs/tasks/M1-3-lexer.md) (after M1-1)
- [x] [M1-4: Completion test cases](docs/tasks/M1-4-completion-cases.md) (after M1-1)
- [x] [M1-5: Parser and scope](docs/tasks/M1-5-parser-scope.md) (after M1-2, M1-3)
- [x] [M1-6: App service and command-line tool](docs/tasks/M1-6-app-cli.md) (after M1-2)
- [x] [M1-7: Suggestions and ranking](docs/tasks/M1-7-suggestions.md) (after M1-4, M1-5)
- [x] [M1-8: Fuzzing and benchmarks](docs/tasks/M1-8-fuzz-bench.md) (after M1-6, M1-7)
- [x] **M1 gate** passes, see [GATES.md](docs/tasks/GATES.md)

## M2: connection and introspection

- [x] [M2-1: Database test lab](docs/tasks/M2-1-test-lab.md) (after M1 gate)
- [x] [M2-2: Profiles, Keychain and cache](docs/tasks/M2-2-profiles-cache.md) (after M1 gate)
- [x] [M2-3: JDBC URI](docs/tasks/M2-3-jdbc-uri.md) (after M1 gate)
- [x] [M2-4: MySQL sessions and TLS](docs/tasks/M2-4-mysql-tls.md) (after M2-1)
- [x] [M2-5: SSH tunnel](docs/tasks/M2-5-ssh.md) (after M2-1)
- [x] [M2-6: Introspection](docs/tasks/M2-6-introspection.md) (after M2-4)
- [x] [M2-7: Connection service](docs/tasks/M2-7-connection-service.md) (after M2-2, M2-3, M2-4, M2-5, M2-6)
- [x] [M2-8: Connection failure suite](docs/tasks/M2-8-failure-suite.md) (after M2-7)
- [x] **M2 gate** passes, see [GATES.md](docs/tasks/GATES.md)

## M3: editor and tabs

- [x] [M3-1: Window shell and themes](docs/tasks/M3-1-shell-themes.md) (after M2 gate)
- [x] [M3-2: File storage](docs/tasks/M3-2-file-storage.md) (after M2 gate)
- [x] [M3-3: Editor and live completion](docs/tasks/M3-3-editor.md) (after M3-1)
- [x] [M3-4: Tabs and session restore](docs/tasks/M3-4-tabs.md) (after M3-1, M3-2)
- [x] [M3-5: Connection form and schema tree](docs/tasks/M3-5-connection-tree.md) (after M3-1)
- [x] **M3 gate** passes, see [GATES.md](docs/tasks/GATES.md)

## M4: running and results

- [x] [M4-1: Run, cancel and limits](docs/tasks/M4-1-run-cancel.md) (after M3 gate)
- [x] [M4-2: Result store and export](docs/tasks/M4-2-result-store.md) (after M3 gate)
- [x] [M4-3: Run service and safety](docs/tasks/M4-3-run-service.md) (after M4-1, M4-2)
- [x] [M4-4: Results grid](docs/tasks/M4-4-results-grid.md) (after M4-3)
- [x] **M4 gate** passes, see [GATES.md](docs/tasks/GATES.md)

## M5: finish

- [x] [M5-1: States, themes and accessibility](docs/tasks/M5-1-polish.md) (after M4 gate)
- [x] [M5-2: Performance and architecture proof](docs/tasks/M5-2-performance.md) (after M4 gate)
- [~] [M5-3: Release and docs](docs/tasks/M5-3-release.md) (after M5-1, M5-2)
  Blocked: a signed app needs the owner's Apple Developer membership and a clean Mac. Until then a tag builds an image that is not notarized (`DECISIONS.md` entry 144); that workflow has not run yet. Everything else is done.
- [ ] **M5 gate** passes, see [GATES.md](docs/tasks/GATES.md)

## Asked for by the owner after M5

- [x] Query history, and copying in a format to choose (`DECISIONS.md` entries 111 to 119)
- [x] Favorite queries with a name and an alias (`DECISIONS.md` entries 135 to 139)
- [x] Well-known themes and a choice of font (`DECISIONS.md` entries 133 and 134)
- [x] An overview of the project for every agent, and a check of the documents (`docs/README.md`)

## PostgreSQL

Asked for by the owner. See `DECISIONS.md` entries 120 to 132.

- [x] Sessions, TLS, running, cancelling and introspection, tested on 9.0, 9.6, 14 and 18
- [x] Lexer, splitter and classifier
- [x] Parser, scope and completion
- [x] Connection URIs, the choice of engine and the database in the form, and the command-line tool
- [x] The owner decided to bring the branch into `master` (`DECISIONS.md` entry 140)

## Phase 2

Approved by the owner, to be built now (`DECISIONS.md` entries 145 to 150). What: [PRD for phase 2](docs/PRD-phase-2.md). How: [TRD for phase 2](docs/TRD-phase-2.md). The "Tasks" table there says which parts each task builds.

Take the first task that is ready. The open items of the M5 gate do not block phase 2. The gates are the "Done when" lists in the PRD for phase 2. Write the task documents of a milestone before its first task.

- [x] PRD and TRD for phase 2 written, and the owner's answers applied
- [x] Write the task documents for M6

### M6: daily writing

- [x] [M6-1: Contracts](docs/tasks/M6-1-contracts.md)
- [x] [M6-2: Parameters](docs/tasks/M6-2-parameters.md) (after M6-1)
- [x] [M6-3: Explain](docs/tasks/M6-3-explain.md) (after M6-1)
- [x] [M6-4: Find and filter](docs/tasks/M6-4-find-filter.md) (after M6-1)
- [x] [M6-5: Go to definition](docs/tasks/M6-5-go-to-definition.md) (after M6-1)
- [x] **M6 gate** passes, see [GATES.md](docs/tasks/GATES.md)

### M7: results

- [x] Write the task documents for M7
- [x] [M7-1: Column origins](docs/tasks/M7-1-column-origins.md) (after M6 gate)
- [x] [M7-2: Export and pins](docs/tasks/M7-2-export-pins.md) (after M6 gate)
- [x] [M7-3: Follow a key](docs/tasks/M7-3-follow-key.md) (after M7-1, M7-2)
- [x] **M7 gate** passes, see [GATES.md](docs/tasks/GATES.md)

### M8: editor

- [x] Write the task documents for M8
- [ ] [M8-1: Formatter](docs/tasks/M8-1-formatter.md) (after M7 gate)
- [ ] [M8-2: Refactoring](docs/tasks/M8-2-refactoring.md) (after M8-1)
- [ ] **M8 gate** passes

### M9: MCP

- [ ] M9-1: Threat review (after M8 gate)
- [ ] M9-2: Helper and schema tools (after M9-1)
- [ ] M9-3: Queries and proposals (after M9-2)
- [ ] **M9 gate** passes

### M10: data

- [ ] M10-1: Change layer and applying (after M8 gate)
- [ ] M10-2: Editing in the grid (after M10-1)
- [ ] M10-3: Charts (after M8 gate)
- [ ] **M10 gate** passes

### M11: schema

- [ ] M11-1: ER diagrams (after M10 gate)
- [ ] M11-2: Table designer (after M10 gate)
- [ ] **M11 gate** passes

### M12: servers

- [ ] M12-1: Password command (after M8 gate)
- [ ] M12-2: MariaDB (after M8 gate)
- [ ] **M12 gate** passes

### M13: AI

- [ ] M13-1: AI (after M9 gate)
- [ ] **M13 gate** passes

### M14: sync

- [ ] M14-1: Sync (after M8 gate)
- [ ] **M14 gate** passes

## Owner

- [x] Choose a license (`DECISIONS.md` entry 143)
- [ ] Before selling: settle any claim of the employer in writing, let a lawyer read the licenses, check the name for trademarks, and decide how a paid license is sold
- [ ] Get an Apple Developer membership, to finish M5-3
- [ ] Look at every state in [M5-states.md](docs/reports/M5-states.md) and comment
- [ ] Close other programs and run `scripts/measure/run.sh window`, to settle the scrolling target
- [ ] Before the repository is public: confirm the app's identifier (`DECISIONS.md` entry 107)
- [ ] Before M13 is released: ask Anthropic to confirm that Raptor may run the user's own Claude Code (TRD for phase 2, M13)
