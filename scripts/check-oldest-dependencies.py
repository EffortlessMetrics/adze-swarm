#!/usr/bin/env python3
"""Build the published crates with the oldest dependencies their manifests allow.

The published crates and samples/downstream-demo are copied to a temporary
workspace without dev-only dependencies of the crates. Each external
dependency is then lowered to the oldest version that Cargo accepts together
with the others. The crates must compile with all features, and the sample must
pass its tests with the default parser and with GLR.

Cargo's own `-Z direct-minimal-versions` is not used. It refuses to resolve
when any transitive dependency needs more than a declared minimum, so it asks
for nearly the newest versions and says nothing about the declared ones.
"""

import argparse
import json
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import urllib.request
from functools import cache
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SAMPLE = "samples/downstream-demo"
RELEASE = re.compile(r"\d+\.\d+\.\d+")


def key(version):
    return tuple(int(part) for part in version.split("+")[0].split("."))


def floor(requirement):
    """The oldest version a caret or exact requirement names."""
    match = re.fullmatch(r"[\^=]?(\d+(?:\.\d+){0,2})", requirement)
    if not match:
        raise ValueError(f"unsupported version requirement {requirement!r}")
    parts = key(match[1])
    return parts + (0,) * (3 - len(parts))


def compatible(version, oldest):
    """Whether a caret requirement for `oldest` accepts `version`."""
    fixed = next((i for i, part in enumerate(oldest) if part), 2) + 1
    return version >= oldest and version[:fixed] == oldest[:fixed]


def remove_dev_tables(manifest):
    """Drop dev-dependencies, their feature entries and extra targets."""
    data = tomllib.loads(manifest)
    regular = set(data.get("dependencies", {}))
    for target in data.get("target", {}).values():
        regular |= set(target.get("dependencies", {}))
    dev_only = set(data.get("dev-dependencies", {})) - regular
    lines, skipping = [], False
    for line in manifest.splitlines():
        if line.lstrip().startswith("["):
            skipping = bool(
                re.match(r"\s*\[(.*dev-dependencies|\[(test|bench|example)\])", line)
            )
        if not skipping:
            lines.append(line)
    text = "\n".join(lines) + "\n"
    for name in dev_only:
        text = re.sub(rf'"(dep:)?{re.escape(name)}([/?][^"]*)?",?\s*', "", text)
    return text


def metadata(directory):
    command = ["cargo", "metadata", "--no-deps", "--format-version", "1"]
    return json.loads(subprocess.check_output(command, cwd=directory))["packages"]


def make_workspace(destination):
    published = [p for p in metadata(ROOT) if p["publish"] != []]
    members = [
        str(Path(p["manifest_path"]).parent.relative_to(ROOT)) for p in published
    ]
    ignore = shutil.ignore_patterns("target", "fuzz")
    for member in [*members, SAMPLE]:
        shutil.copytree(ROOT / member, destination / member, ignore=ignore)
    for member in members:
        manifest = destination / member / "Cargo.toml"
        manifest.write_text(remove_dev_tables(manifest.read_text()))
    root = (ROOT / "Cargo.toml").read_text()
    root = re.sub(r"(?ms)^exclude = \[.*?^\]\n", "", root, count=1)
    root, replaced = re.subn(
        r"(?ms)^members = \[.*?^\]",
        lambda _: f"members = {json.dumps([*members, SAMPLE])}",
        root,
        count=1,
    )
    if replaced != 1:
        raise RuntimeError("could not find the workspace members")
    (destination / "Cargo.toml").write_text(root)
    shutil.copy(ROOT / "rust-toolchain.toml", destination)
    return [p["name"] for p in published]


def requirements(workspace):
    found = {}
    for package in metadata(workspace):
        for dependency in package["dependencies"]:
            if not dependency.get("path"):
                found.setdefault(dependency["name"], set()).add(dependency["req"])
    return found


@cache
def published_versions(name):
    lower = name.lower()
    prefix = {1: "1", 2: "2", 3: f"3/{lower[0]}"}.get(
        len(lower), f"{lower[:2]}/{lower[2:4]}"
    )
    url = f"https://index.crates.io/{prefix}/{lower}"
    with urllib.request.urlopen(url, timeout=60) as response:
        entries = [json.loads(line) for line in response.read().splitlines()]
    versions = [e["vers"] for e in entries if not e["yanked"]]
    return sorted((v for v in versions if RELEASE.fullmatch(v.split("+")[0])), key=key)


def locked_versions(workspace, name):
    lock = tomllib.loads((workspace / "Cargo.lock").read_text())
    return [p["version"] for p in lock["package"] if p["name"] == name]


def lower(workspace, name, oldest):
    """Move one dependency to the oldest version Cargo accepts."""
    current = [
        v
        for v in locked_versions(workspace, name)
        if RELEASE.fullmatch(v.split("+")[0]) and compatible(key(v), oldest)
    ]
    if not current:
        raise RuntimeError(f"no locked version of {name} matches its requirement")
    start = chosen = max(current, key=key)
    older = [
        v
        for v in published_versions(name)
        if compatible(key(v), oldest) and key(v) < key(chosen)
    ]
    low, high, attempt = 0, len(older), 0
    while low < high:
        command = ["cargo", "update", "-p", f"{name}@{chosen}"]
        command += ["--precise", older[attempt]]
        result = subprocess.run(command, cwd=workspace, capture_output=True)
        if result.returncode == 0:
            chosen, high = older[attempt], attempt
        else:
            low = attempt + 1
        attempt = (low + high) // 2
    return chosen, chosen != start


def lower_all(workspace):
    found = requirements(workspace)
    chosen = {}
    # Lowering one dependency can allow another to go lower.
    for _ in range(6):
        changed = False
        for name, wanted in sorted(found.items()):
            chosen[name], moved = lower(workspace, name, min(map(floor, wanted)))
            changed |= moved
        if not changed:
            break
    else:
        raise RuntimeError("dependency versions did not settle")
    for name, wanted in sorted(found.items()):
        print(f"{name:26} {chosen[name]:12} from {', '.join(sorted(wanted))}")
    sys.stdout.flush()


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--keep", type=Path, help="use this new directory and keep it")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temporary:
        workspace = args.keep.resolve() if args.keep else Path(temporary) / "workspace"
        workspace.mkdir(parents=True)
        crates = make_workspace(workspace)
        subprocess.run(["cargo", "generate-lockfile"], cwd=workspace, check=True)
        lower_all(workspace)
        packages = [arg for crate in crates for arg in ("-p", crate)]
        sample = ["cargo", "test", "--locked", "-p", "downstream-demo"]
        for command in (
            ["cargo", "check", "--locked", "--all-features", *packages],
            sample,
            [*sample, "--features", "adze/glr,serialization"],
        ):
            print("+", " ".join(command), flush=True)
            result = subprocess.run(command, cwd=workspace)
            if result.returncode:
                return result.returncode
    print(f"{len(crates)} published crates build with their oldest dependencies")
    return 0


if __name__ == "__main__":
    sys.exit(main())
