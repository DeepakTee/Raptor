#!/usr/bin/env bash
# Fuzzes the lexer, splitter, classifier, placeholders, completion and URI parser
# at the same time.
#
#   scripts/fuzz.sh [seconds] [target]    600 seconds for every target by default
#
# Needs a nightly compiler and cargo-fuzz; the project itself stays on the
# version in rust-toolchain.toml:
#
#   rustup toolchain install nightly --profile minimal
#   cargo install cargo-fuzz --locked
#
# A crash is saved in crates/<crate>/fuzz/artifacts. Turn it into a permanent test
# (for SQL, in crates/sql/tests/fuzz_finds.rs), then fix it.
set -euo pipefail
cd "$(dirname "$0")/.."
seconds=${1:-600}
targets=(lexer splitter classifier placeholders completion uri)
[ $# -ge 2 ] && targets=("$2")

folder() { if [ "$1" = uri ]; then echo crates/db/fuzz; else echo crates/sql/fuzz; fi; }

# Every query in the completion cases is a starting point.
python3 - "${targets[@]}" <<'PY'
import hashlib, pathlib, sys
cases = pathlib.Path("crates/sql/tests/completion/cases")
texts = []
for file in sorted(cases.glob("*.txt")):
    for case in file.read_text().split("\ncase:"):
        # The bit that chooses the dialect, see crates/sql/fuzz/src/lib.rs.
        modes = 32 if "postgres" in file.name else 0
        texts.append((modes, "\n".join(l[5:] for l in case.splitlines() if l.startswith("sql: "))))
seeds = {"uri": [
    b"jdbc:mysql://db.example.com:3307/shop?user=app&password=secret&sslMode=VERIFY_CA",
    b"mysql://app:p%40ss@[::1]:3306/shop?useSSL=true&requireSSL=true&serverTimezone=UTC",
    b"jdbc:postgresql://db.example.com/lab?currentSchema=shop,public&ssl=true&connectTimeout=3",
    b"postgres://app:p%40ss@[::1]:5432/lab?sslmode=prefer&currentSchema=%22A%22",
]}
for target in sys.argv[1:]:
    if target != "uri":
        seeds[target] = []
        for modes, text in texts:
            cursor = max(text.find("|"), 0)
            text = text.replace("|", ":a" if target == "placeholders" else "")
            data = bytes([modes, cursor >> 8, cursor & 255]) + text.encode()
            # Values: a text of four letters, a number and NULL.
            seeds[target].append(b"\x13\x04a'\\;" + data if target == "placeholders" else data)
    crate = "db" if target == "uri" else "sql"
    folder = pathlib.Path(f"crates/{crate}/fuzz/corpus/{target}")
    folder.mkdir(parents=True, exist_ok=True)
    for data in seeds[target]:
        (folder / hashlib.sha1(data).hexdigest()).write_bytes(data)
PY

for target in "${targets[@]}"; do
    (cd "$(folder "$target")" && cargo +nightly fuzz build "$target")
done
logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
pids=()
for target in "${targets[@]}"; do
    # A single input may take 5 seconds; more counts as a hang.
    (cd "$(folder "$target")" && exec cargo +nightly fuzz run "$target" -- \
        -max_total_time="$seconds" -timeout=5 -max_len=4096 -dict=words.dict) \
        >"$logs/$target" 2>&1 &
    pids+=($!)
done
failed=0
for i in "${!pids[@]}"; do
    if wait "${pids[$i]}"; then
        echo "ok      ${targets[$i]}: $(grep '^Done' "$logs/${targets[$i]}")"
    else
        echo "FAILED  ${targets[$i]}"
        tail -40 "$logs/${targets[$i]}"
        failed=1
    fi
done
exit $failed
