#!/usr/bin/env bash
# Measures every row of the TRD's performance table, on a release build.
#
#   scripts/measure/run.sh            everything
#   scripts/measure/run.sh window     only the rows that need the screen
#
# Close other programs first. The rows with the screen open a window, which must
# stay visible for about two minutes. The rows with a server need Docker.
set -euo pipefail
cd "$(dirname "$0")/../.."
quietly=(cargo run --quiet --release --locked)

echo "== $(sw_vers -productVersion), $(sysctl -n machdep.cpu.brand_string), load $(sysctl -n vm.loadavg)"

echo "== Launch, idle memory, typing and scrolling, in a window on the screen"
"${quietly[@]}" -p raptor-ui --features profiler --example measure_window
[ "${1:-}" = window ] && exit

echo "== Launch, typing and scrolling, main thread only"
"${quietly[@]}" -p raptor-ui --example measure_launch
"${quietly[@]}" -p raptor-ui --example measure_typing
"${quietly[@]}" -p raptor-ui --example measure_results
echo "== Completion"
"${quietly[@]}" -p raptor-sql --example measure_completion
echo "== Cached catalog"
"${quietly[@]}" -p raptor-store --example measure_cache

if ! docker ps -q --filter label=com.docker.compose.project=raptor-testlab | grep -q .; then
    trap 'testlab/lab.sh down >/dev/null 2>&1' EXIT
    testlab/lab.sh up >/dev/null
fi
if ! testlab/lab.sh mysql mysql84 'SHOW DATABASES' | grep -q large_0; then
    testlab/lab.sh load-large mysql84 >/dev/null
fi
echo "== Introspection"
"${quietly[@]}" -p raptor-db --features db-tests --example measure_introspection
echo "== Added to a query's own time"
cargo test --quiet --release --locked -p raptor-db --features db-tests --test lab \
    the_time_that_running_adds -- --nocapture | grep median
