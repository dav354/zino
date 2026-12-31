#!/usr/bin/env python3
"""Print the licence texts of what the binary contains. `cargo deny` checks which licences the crates may have."""

import json
import os
import re
import subprocess
from pathlib import Path

VENDOR = Path("crates/web/static/vendor")
OWN = re.compile(r"README\.md|SHA256SUMS|LICENSE-.*")
LICENCE = re.compile(r"licen[cs]e|copying|copyright|notice", re.IGNORECASE)


def run(*command):
    return subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True).stdout


def tree(edges):
    return run("cargo", "tree", "--locked", "--edges", edges, "--prefix", "none")


def licences(directory):
    found = (f for f in directory.rglob("*") if LICENCE.search(f.name) and f.is_file())
    return sorted(found)


def crates():
    # Macros write code into the binary. What they are built from stays in the compiler.
    linked = tree("normal,no-proc-macro").splitlines()
    linked += [line for line in tree("normal").splitlines() if "(proc-macro)" in line]
    linked = {tuple(line.split()[:2]) for line in linked if line}
    metadata = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))
    for package in metadata["packages"]:
        name, version = package["name"], package["version"]
        # Our own crates have no source.
        if package["source"] and (name, f"v{version}") in linked:
            work = f"{name} {version} ({package['license']})"
            yield work, licences(Path(package["manifest_path"]).parent)


def scripts():
    for script in VENDOR.iterdir():
        if not OWN.fullmatch(script.name):
            yield script.name, [VENDOR / f"LICENSE-{script.name.split('.')[0]}"]


def standard_library():
    """Rust's own COPYRIGHT-library.html lacks linked parts such as miniz_oxide and compiler-builtins."""
    source = Path(os.environ["RUST_SRC_PATH"])
    built = Path(run("rustc", "--print", "target-libdir").strip()).glob("lib*.rlib")
    built = {library.name[3:].rsplit("-", 1)[0] for library in built}
    for crate in (source / "vendor").iterdir():
        if re.split(r"-\d", crate.name)[0].replace("-", "_") in built:
            yield f"Rust standard library: {crate.name}", licences(crate)
    for part in source.iterdir():
        if part.name != "vendor" and (files := licences(part)):
            yield f"Rust standard library: {part.name}", files


texts = {}
for work, files in sorted([*crates(), *scripts(), *standard_library()]):
    if not files:
        raise SystemExit(f"{work} ships no licence text")
    for file in files:
        users = texts.setdefault(file.read_text().strip("\n"), [])
        if work not in users:
            users.append(work)

print("Zino contains the works below, each list followed by a licence text they ship.")
print("LICENSES-rust.html covers the rest of the Rust standard library.")
for text, users in texts.items():
    print("\n" + "=" * 80, *users, "=" * 80, text, sep="\n")
