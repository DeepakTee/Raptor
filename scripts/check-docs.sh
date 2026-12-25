#!/usr/bin/env bash
# Finds broken links between the documents, and decisions with a wrong number.
set -euo pipefail
cd "$(dirname "$0")/.."

python3 - <<'PY'
import pathlib, re, subprocess, sys

# New files count too, but not those that git ignores.
listed = subprocess.run(
    ["git", "ls-files", "-co", "--exclude-standard", "*.md"],
    check=True, capture_output=True, text=True,
).stdout.splitlines()
errors = []
for name in listed:
    path = pathlib.Path(name)
    if not path.exists():
        continue
    for number, line in enumerate(path.read_text().splitlines(), 1):
        # Links in code are examples.
        for target in re.findall(r"\]\(([^)\s]+)\)", re.sub(r"`[^`]*`", "", line)):
            if re.match(r"[a-z]+:|#", target):
                continue
            if not (path.parent / target.split("#")[0]).exists():
                errors.append(f"{name}:{number}: broken link: {target}")

entries = re.findall(r"^(\d+)\. ", pathlib.Path("DECISIONS.md").read_text(), re.M)
for expected, found in enumerate(map(int, entries), 1):
    if expected != found:
        errors.append(f"DECISIONS.md: entry {found} should have the number {expected}")
        break

for error in errors:
    print(f"error: {error}", file=sys.stderr)
sys.exit(1 if errors else 0)
PY
echo "Documents check passed."
