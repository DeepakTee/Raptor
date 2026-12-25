#!/usr/bin/env bash
# Enforces ARC-1, ARC-2 and UI-6: which crates may link to which, what the pure
# crates may reach, and no color literals in crates/ui.
set -euo pipefail
cd "$(dirname "$0")/.."

metadata=$(mktemp)
trap 'rm -f "$metadata"' EXIT
cargo metadata --format-version 1 --locked --filter-platform aarch64-apple-darwin >"$metadata"

python3 - "$metadata" <<'PY'
import json, pathlib, re, sys

meta = json.load(open(sys.argv[1]))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
ours = {packages[i]["name"]: i for i in meta["workspace_members"]}
errors = []

# ARC-1, plus the cli crate (DECISIONS.md entry 2). Dev-dependencies count too.
allowed = {
    "raptor-ui": {"raptor-app"},
    "raptor-cli": {"raptor-app"},
    "raptor-app": {"raptor-sql", "raptor-catalog", "raptor-db", "raptor-store"},
    "raptor-sql": {"raptor-catalog"},
    "raptor-db": {"raptor-catalog"},
    "raptor-store": {"raptor-catalog"},
    "raptor-catalog": set(),
}
for name, pkg_id in ours.items():
    if name not in allowed:
        errors.append(f"{name}: unknown crate; add it to the allowed links")
        continue
    # A crate may name itself as a dev-dependency to turn on its own test feature.
    links = {d["name"] for d in packages[pkg_id]["dependencies"] if d["name"] in ours} - {name}
    for bad in sorted(links - allowed[name]):
        errors.append(f"{name} -> {bad}: link not allowed (ARC-1)")

def is_ui(name):
    return name == "gpui" or name.startswith(("gpui-", "gpui_"))

def is_io(name):
    return name in {"tokio", "mysql_async", "postgres-protocol", "rustls", "mio", "hyper", "reqwest", "russh"}

forbidden = {
    "raptor-app": is_ui,
    "raptor-cli": is_ui,
    "raptor-sql": lambda n: is_ui(n) or is_io(n),
    "raptor-catalog": lambda n: is_ui(n) or is_io(n),
}
for name, bad in forbidden.items():
    start = ours[name]
    came_from, queue = {start: None}, [start]
    while queue:
        current = queue.pop(0)
        for dep in nodes[current]["deps"]:
            if all(k["kind"] == "dev" for k in dep["dep_kinds"]):
                continue
            if dep["pkg"] not in came_from:
                came_from[dep["pkg"]] = current
                queue.append(dep["pkg"])
    for reached in came_from:
        if bad(packages[reached]["name"]):
            path, step = [], reached
            while step:
                path.append(packages[step]["name"])
                step = came_from[step]
            errors.append(f"{name} reaches a forbidden crate: {' -> '.join(reversed(path))} (ARC-2)")

# UI-6: every color comes from a theme file, never from Rust code.
color = re.compile(
    r"\b(?:rgb|rgba|hsla|hsl|oklch)\s*\("
    r"|\b(?:Rgba|Hsla)\s*\{"
    r"|\bgpui(?:_kit)?::(?:\w+::)*(?:black|white|red|green|blue|yellow)\s*\("
    r"|\"#(?:[0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})\""
)
for path in sorted(pathlib.Path("crates/ui").rglob("*.rs")):
    for number, line in enumerate(path.read_text().splitlines(), 1):
        code = line.split("//", 1)[0]
        if color.search(code):
            errors.append(f"{path}:{number}: color literal (UI-6): {code.strip()}")

for error in errors:
    print(f"error: {error}", file=sys.stderr)
sys.exit(1 if errors else 0)
PY
echo "Architecture check passed."
