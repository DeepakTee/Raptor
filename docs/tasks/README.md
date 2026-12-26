# Tasks

Progress is tracked in [next-steps.md](../../next-steps.md).

Give one document to one agent. Suggested prompt:

> Do the task in `docs/tasks/M1-2-catalog.md`. Follow "Working on a task" in `CLAUDE.md`.

Claude Code loads `CLAUDE.md` by itself when started in this repository. Tell any other agent to read it first.

Milestones run strictly in order: start one only after the previous gate in [GATES.md](GATES.md) passes. Within a milestone, tasks in the same wave can run in parallel, each in its own git worktree or branch. Merge a wave before starting the next.

| Wave | Tasks | Depends on |
| --- | --- | --- |
| **M0: foundation and UI trial** | | |
| 1 | [M0-1 Workspace and CI](M0-1-workspace-ci.md) | nothing |
| 2 | [M0-2 UI trial](M0-2-ui-trial.md) | M0-1 |
| **M1: completion engine** | | |
| 1 | [M1-1 Core contracts](M1-1-contracts.md) | M0 gate |
| 2 | [M1-2 Catalog](M1-2-catalog.md) · [M1-3 Lexer, splitter, classifier](M1-3-lexer.md) · [M1-4 Completion test cases](M1-4-completion-cases.md) | M1-1 |
| 3 | [M1-5 Parser and scope](M1-5-parser-scope.md) · [M1-6 App service and CLI](M1-6-app-cli.md) | M1-5: M1-2, M1-3. M1-6: M1-2 |
| 4 | [M1-7 Suggestions and ranking](M1-7-suggestions.md) | M1-4, M1-5 |
| 5 | [M1-8 Fuzzing and benchmarks](M1-8-fuzz-bench.md) | M1-6, M1-7 |
| **M2: connection and introspection** | | |
| 1 | [M2-1 Database test lab](M2-1-test-lab.md) · [M2-2 Profiles, Keychain, cache](M2-2-profiles-cache.md) · [M2-3 JDBC URI](M2-3-jdbc-uri.md) | M1 gate |
| 2 | [M2-4 MySQL sessions and TLS](M2-4-mysql-tls.md) · [M2-5 SSH tunnel](M2-5-ssh.md) | M2-1 |
| 3 | [M2-6 Introspection](M2-6-introspection.md) | M2-4 |
| 4 | [M2-7 Connection service](M2-7-connection-service.md) | M2-2 to M2-6 |
| 5 | [M2-8 Connection failure suite](M2-8-failure-suite.md) | M2-7 |
| **M3: editor and tabs** | | |
| 1 | [M3-1 Window shell and themes](M3-1-shell-themes.md) · [M3-2 File storage](M3-2-file-storage.md) | M2 gate |
| 2 | [M3-3 Editor and live completion](M3-3-editor.md) · [M3-4 Tabs and session restore](M3-4-tabs.md) · [M3-5 Connection form and schema tree](M3-5-connection-tree.md) | M3-1; M3-4 also needs M3-2 |
| **M4: running and results** | | |
| 1 | [M4-1 Run, cancel, limits](M4-1-run-cancel.md) · [M4-2 Result store and export](M4-2-result-store.md) | M3 gate |
| 2 | [M4-3 Run service and safety](M4-3-run-service.md) | M4-1, M4-2 |
| 3 | [M4-4 Results grid](M4-4-results-grid.md) | M4-3 |
| **M5: finish** | | |
| 1 | [M5-1 States, themes, accessibility](M5-1-polish.md) · [M5-2 Performance and architecture proof](M5-2-performance.md) | M4 gate |
| 2 | [M5-3 Release and docs](M5-3-release.md) | M5-1, M5-2 |
| **M6: daily writing** | | |
| 1 | [M6-1 Contracts](M6-1-contracts.md) | nothing |
| 2 | [M6-2 Parameters](M6-2-parameters.md) · [M6-3 Explain](M6-3-explain.md) · [M6-4 Find and filter](M6-4-find-filter.md) · [M6-5 Go to definition](M6-5-go-to-definition.md) | M6-1 |
| **M7: results** | | |
| 1 | [M7-1 Column origins](M7-1-column-origins.md) · [M7-2 Export and pins](M7-2-export-pins.md) | M6 gate |
| 2 | [M7-3 Follow a key](M7-3-follow-key.md) | M7-1, M7-2 |
| **M8: editor** | | |
| 1 | [M8-1 Formatter](M8-1-formatter.md) | M7 gate |
| 2 | [M8-2 Refactoring](M8-2-refactoring.md) | M8-1 |

Later milestones of [phase 2](../TRD-phase-2.md) get their documents when they begin.
