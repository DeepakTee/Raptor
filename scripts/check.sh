#!/usr/bin/env bash
# Every check a task must pass, in one command. Independent checks run at the
# same time; clippy has a build folder of its own so that it need not wait for
# the tests. Prints the output of whatever fails.
set -uo pipefail
cd "$(dirname "$0")/.."
logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT

names=() pids=()
start() {
    local name=$1
    shift
    "$@" >"$logs/$name" 2>&1 &
    names+=("$name") pids+=($!)
}
start format cargo fmt --all --check
start architecture scripts/check-arch.sh
start documents scripts/check-docs.sh
start clippy env CARGO_TARGET_DIR=target/clippy \
    cargo clippy --workspace --all-targets --locked -- -D warnings
start tests cargo test --workspace --locked
start deny cargo deny --log-level error check

failed=0
for i in "${!pids[@]}"; do
    if wait "${pids[$i]}"; then
        echo "ok      ${names[$i]}"
    else
        echo "FAILED  ${names[$i]}"
        cat "$logs/${names[$i]}"
        failed=1
    fi
done
exit $failed
