#!/usr/bin/env bash
# Every check a task must pass, in one command.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all --check
scripts/check-arch.sh
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny --log-level error check
