#!/usr/bin/env python3
"""Prints the licenses of everything that ends up inside a download.

    hack/licenses.py aarch64-apple-darwin x86_64-apple-darwin > THIRD-PARTY.txt

Nearly all of them ask that their text travels with the program. This reads
them where Cargo and Zig unpacked them, so it runs after a build.
"""
import json
import pathlib
import subprocess
import sys

NAMES = ("license", "licence", "copying", "notice", "copyright", "unlicense")


def texts(folder):
    """The license files at the top of a package."""
    found = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(NAMES)]
    return [f.read_text(errors="replace").strip() for f in found]


def crates(target):
    """What is linked in. Build scripts and macros leave nothing behind."""
    out = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target],
        check=True, stdout=subprocess.PIPE,
    ).stdout
    data = json.loads(out)
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    todo = [i for i, p in packages.items() if p["name"] == "omassh-app"]
    seen = {}
    while todo:
        package = packages[todo.pop()]
        if package["id"] in seen or any("proc-macro" in t["kind"] for t in package["targets"]):
            continue
        seen[package["id"]] = package
        for dep in nodes[package["id"]]["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    return [p for p in seen.values() if p["source"]]


def ghostty():
    """Its terminal, and the libraries Zig unpacked to build it."""
    root = pathlib.Path(".tools/ghostty")
    yield "Ghostty", root
    named = {f.parent.name: f.read_text() for f in root.glob("pkg/*/build.zig.zon")}
    for folder in sorted((root / "zig-pkg").iterdir()):
        # Some are only called by their checksum. Whoever asks for one knows
        # its name. These two read C headers during the build.
        name = next((n for n, asked in named.items() if folder.name in asked), folder.name.split("-")[0])
        if name not in ("aro", "translate-c"):
            yield name, folder


def main():
    # Windows would write these in an encoding that lacks half the names.
    sys.stdout.reconfigure(encoding="utf-8")
    entries, without = {}, []
    for target in sys.argv[1:]:
        for package in crates(target):
            title = f'{package["name"]} {package["version"]}'
            found = texts(pathlib.Path(package["manifest_path"]).parent)
            for text in found:
                entries.setdefault(text, set()).add(title)
            if not found:
                people = ", ".join(package["authors"]) or package["repository"] or "its authors"
                without.append(f'{title}: {package["license"]}, by {people}')
    for name, folder in ghostty():
        for text in texts(folder):
            entries.setdefault(text, set()).add(name)
    print("Omassh contains the work of many others. These are their licenses.\n")
    print("Packages that name a license without including its text:\n")
    for line in sorted(set(without)):
        print(f"  {line}")
    for text, titles in sorted(entries.items(), key=lambda e: sorted(e[1])[0].lower()):
        print("\n" + "=" * 78)
        print("\n".join(sorted(titles, key=str.lower)))
        print("-" * 78 + "\n" + text)


main()
