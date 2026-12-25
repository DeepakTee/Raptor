#!/usr/bin/env bash
# Counts the CPU instructions of completion and splitting, and fails if either
# rose by more than 20% (PRF-1). Counts vary far less than times.
#
#   scripts/instructions.sh             compare with the baseline
#   scripts/instructions.sh --accept    make the current counts the baseline
#
# Accept only a rise that is worth it, and say why in the commit message.
#
# Needs Linux on arm64 and valgrind; elsewhere it runs itself in Docker. The
# baseline holds only for that processor type and compiler.
set -euo pipefail
cd "$(dirname "$0")/.."
baseline=crates/sql/benches/instructions.txt

if [ "$(uname -s)" != Linux ]; then
    docker build --quiet --platform linux/arm64 -t raptor-linux scripts/linux >/dev/null
    exec docker run --rm --platform linux/arm64 -e ARTIFICIAL_SLOWDOWN \
        -v "$PWD:/src" -v raptor-linux-target:/target -v raptor-linux-cargo:/usr/local/cargo/registry \
        -e CARGO_TARGET_DIR=/target -e RUSTUP_TOOLCHAIN=1.100.1 raptor-linux scripts/instructions.sh "$@"
fi

target=${CARGO_TARGET_DIR:-target}
# Symbols, so that the measured function can be found.
CARGO_PROFILE_RELEASE_DEBUG=1 cargo build --quiet --release --locked -p raptor-sql \
    --example count_instructions

counts=$(mktemp)
for what in completion split; do
    (
        out=$(mktemp)
        valgrind --quiet --tool=callgrind --callgrind-out-file="$out" --collect-atstart=no \
            '--toggle-collect=*measured_work*' "$target/release/examples/count_instructions" "$what"
        echo "$what $(sed -n 's/^\(summary\|totals\): *//p' "$out" | head -1)" >>"$counts"
    ) &
done
wait
sort -o "$counts" "$counts"

if [ "${1:-}" = --accept ]; then
    cat "$counts" | tee "$baseline"
    exit
fi
failed=0
while read -r what count; do
    old=$(awk -v w="$what" '$1 == w { print $2 }' "$baseline")
    if [ -z "$old" ] || [ -z "$count" ] || [ "$count" -eq 0 ]; then
        echo "FAILED  $what: nothing to compare (now '$count', before '$old')"
        failed=1
        continue
    fi
    change=$(awk -v a="$old" -v b="$count" 'BEGIN { printf "%+.1f", (b / a - 1) * 100 }')
    if [ $((count * 100)) -gt $((old * 120)) ]; then
        echo "FAILED  $what: $count instructions, $change% against $old"
        failed=1
    else
        echo "ok      $what: $count instructions, $change% against $old"
    fi
done <"$counts"
[ "$(wc -l <"$counts")" -eq 2 ] || { echo "FAILED  a measurement is missing"; failed=1; }
exit $failed
