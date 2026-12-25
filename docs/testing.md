# Testing

| Command | Covers | Needs |
| --- | --- | --- |
| `scripts/check.sh` | Format, architecture, links between documents, `clippy`, all tests except the database ones, `cargo deny` | Nothing |
| `scripts/db-tests.sh` | Sessions, tunnels, connection failures, the command-line tool, the window and a front end without one, on MySQL 8.0, 8.4 and 9.7 and PostgreSQL 9.0, 9.6, 14 and 18 | Docker |
| `scripts/measure/run.sh` | Every performance target | A quiet Mac with a screen, and Docker |
| `scripts/instructions.sh` | CPU instructions of completion and splitting | Docker, or Linux on arm64 with `valgrind` |
| `scripts/fuzz.sh` | Random input for the pure parsers | A nightly compiler and `cargo-fuzz` |

GitHub runs the first and the last two. The database tests run only on the owner's Mac, because GitHub's hosted Macs cannot run containers.

## The lab

`scripts/db-tests.sh` starts disposable servers, runs the tests behind the `db-tests` feature, and removes what it started. It fails when Docker is missing. While working on database tests, keep the lab running, which saves about 10 seconds each time:

```bash
testlab/lab.sh up
scripts/db-tests.sh            # leaves a lab that was already running alone
testlab/lab.sh down
```

| Server | What it is |
| --- | --- |
| `mysql80`, `mysql84`, `mysql97` | The three supported versions, with TLS from the lab's own authority |
| `pg90`, `pg96`, `pg14`, `pg18` | PostgreSQL, with TLS from the same authority, except `pg90`, which has none. 9.0 is built from source, which takes a few minutes the first time |
| `hidden` | Like `mysql84`, but only the SSH servers reach it |
| `notls` | Has no TLS |
| `wronghost` | A valid certificate for another host |
| `lowercase` | `lower_case_table_names=1` |
| `ssh` | Reaches every database. Logs in with a key, a locked key or a password |
| `jump`, `inner` | `inner` reaches the databases and is reached only through `jump` |

Everything listens on random ports of `127.0.0.1`. Keys, certificates and ports are made for each run in `testlab/run`, which git ignores. Passwords in `testlab/` are for these servers only.

`testlab/lab.sh help` lists the other commands: cut SSH connections, swap the SSH host key, stop a server, capture traffic between SSH server and database, and load 5,000 tables. `testlab/lab.rs` gives tests the ports and keys.

Never point a test at another server.

## The owner's Mac as test machine

These steps are the owner's, and are not done yet (TRD, TST-1 to TST-4):

1. Create a private copy of the repository. Attach the self-hosted runner to that copy, never to the public repository, where a stranger's pull request could run code on the Mac.
2. Create a separate macOS account for the runner, without work credentials, SSH keys or access to work servers.
3. Push only reviewed commits to the private copy, and run `scripts/db-tests.sh` there.
4. Run it before each milestone and release. If the Mac is off, the job waits; never skip it.
