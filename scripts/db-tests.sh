#!/usr/bin/env bash
# Runs the tests that need a database: scripts/db-tests.sh [test name]
#
# Starts the lab if none is running, and removes only a lab that it started. So
# while working on these tests, start one with `testlab/lab.sh up` and keep it.
# Fails without Docker; it never skips.
set -euo pipefail
cd "$(dirname "$0")/.."

docker info >/dev/null 2>&1 || {
    echo "Docker is not running, and the database tests need it." >&2
    exit 1
}
if [ -z "$(docker ps -q --filter label=com.docker.compose.project=raptor-testlab)" ]; then
    trap 'testlab/lab.sh down >/dev/null 2>&1' EXIT
    testlab/lab.sh up >/dev/null
fi
cargo test --locked -p raptor-db -p raptor-app -p raptor-cli -p raptor-ui \
    --features raptor-db/db-tests,raptor-app/db-tests,raptor-cli/db-tests,raptor-ui/db-tests \
    --test lab --test connection_failures --test headless "$@"
