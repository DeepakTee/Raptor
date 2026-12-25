#!/usr/bin/env python3
"""Writes the licenses of everything that is part of the app to standard output.

Reads the license files that each package brings along. Fails if a package has
neither such a file nor a known license, so that none goes missing unseen.
"""
import collections
import json
import pathlib
import subprocess
import sys

root = pathlib.Path(__file__).resolve().parents[2]
command = ["cargo", "metadata", "--format-version", "1", "--locked",
           "--filter-platform", "aarch64-apple-darwin"]
meta = json.loads(subprocess.check_output(command, cwd=root))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

# Everything the app links to. Build tools and test helpers are not part of it.
start = next(i for i in meta["workspace_members"] if packages[i]["name"] == "raptor-ui")
found, left = set(), [start]
while left:
    here = left.pop()
    if here in found:
        continue
    found.add(here)
    left += [d["pkg"] for d in nodes[here]["deps"]
             if any(kind["kind"] is None for kind in d["dep_kinds"])]

NAMES = ("license", "licence", "copying", "notice", "copyright", "unlicense")
texts, bare = collections.defaultdict(list), []
for package in sorted((packages[i] for i in found), key=lambda p: (p["name"], p["version"])):
    if package["source"] is None:
        continue
    name = f"{package['name']} {package['version']} ({package['license']})"
    folder = pathlib.Path(package["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir())
             if f.is_file() and f.name.lower().startswith(NAMES)]
    if not files:
        if not package["license"]:
            sys.exit(f"{name} has no license")
        bare.append(f"{name}  {package.get('repository') or ''}")
    for file in files:
        texts[file.read_text(errors="replace").strip()].append(name)

texts[(root / "crates/ui/assets/fonts/OFL.txt").read_text().strip()].append(
    "JetBrains Mono, the font of the editor (OFL-1.1)")

themes = (root / "crates/ui/assets/themes/THEMES.txt").read_text().strip()
texts[themes].append("The colors of the well-known themes (MIT)")

print("Raptor contains software by others, under these licenses.\n")
for text, names in sorted(texts.items(), key=lambda item: item[1][0].lower()):
    print("=" * 78)
    print("\n".join(sorted(set(names), key=str.lower)))
    print("-" * 78)
    print(text + "\n")
if bare:
    print("=" * 78)
    print("These name their license but bring no text along. The licenses are at")
    print("https://spdx.org/licenses.\n")
    print("\n".join(bare))
