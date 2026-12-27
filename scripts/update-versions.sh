#!/usr/bin/env bash
# Set one version on every release crate and on each dependency that names it.
set -euo pipefail

if [[ $# -ne 1 || -z "${1#v}" ]]; then
  echo "Usage: $0 <new-version>" >&2
  exit 1
fi
cd "$(dirname "${BASH_SOURCE[0]}")/.."

graph="$(scripts/release-graph-crates.sh)"
python3 - "${1#v}" "$graph" <<'PY'
import re
import subprocess
import sys
import tomllib
from pathlib import Path

version, crates = sys.argv[1], set(sys.argv[2].split())
# Check the full SemVer grammar first. Cargo cannot read the release graph for
# a second attempt once a manifest holds a version that it rejects.
number = r"(?:0|[1-9][0-9]*)"
label = rf"(?:{number}|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
if not re.fullmatch(rf"{number}(?:\.{number}){{2}}(?:-{label}(?:\.{label})*)?", version):
    sys.exit(f"Not a release version: {version}")
if any(int(part) >= 2**64 for part in version.split("-")[0].split(".")):
    sys.exit(f"Version component too large: {version}")

files = subprocess.check_output(["git", "ls-files", "-z", "*Cargo.toml"], text=True)
manifests = [Path(name) for name in files.split("\0") if name]
updates, found = {}, set()
for path in manifests:
    # Decode bytes so that existing line endings survive the rewrite.
    text = path.read_bytes().decode("utf-8")
    name = tomllib.loads(text.replace("\r\n", "\n")).get("package", {}).get("name")
    section, lines = "", []
    for line in text.splitlines(keepends=True):
        if header := re.match(r"\[+([^\]]+)\]", line):
            section = header[1].strip()
        key = line.split("=", 1)[0].strip()
        if section == "package" and key == "version" and name in crates:
            line = re.sub(r'"[^"]*"', f'"{version}"', line, count=1)
            found.add(name)
        elif section.endswith("dependencies") and key in crates and "path" in line:
            line = re.sub(r'(\bversion\s*=\s*)"[^"]*"', rf'\g<1>"{version}"', line, count=1)
        lines.append(line)
    if "".join(lines) != text:
        updates[path] = "".join(lines)

if missing := crates - found:
    sys.exit(f"No literal package version found for: {', '.join(sorted(missing))}")
for path, text in updates.items():
    path.write_bytes(text.encode("utf-8"))
    print(f"  {path}")
PY

# Record the new workspace versions without upgrading other dependencies.
cargo update --workspace --offline
echo "Set the release crates to ${1#v}."
echo "Standalone lockfiles outside the workspace, such as example/Cargo.lock, still need a refresh."
