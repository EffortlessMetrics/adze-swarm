#!/usr/bin/env python3
"""Prepare a local Cargo directory source for check-installed-starter.py.

The seed selects third-party packages only. Both the CLI installation and the
consumer use registry dependencies, with no patches or checkout paths.
"""

import argparse
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tomllib

driver = runpy.run_path(str(Path(__file__).with_name("check-installed-starter.py")))
REPO = driver["REPO"]
require = driver["require"]
fingerprint = driver["fingerprint"]
extract = runpy.run_path(str(REPO / "xtask/src/local_release_archive.py"))["process_archive"]


def prepare(out, fetch, from_local_receipt=None):
    require(not out.is_relative_to(REPO), "prepare outside the checkout")

    def git(*args):
        return subprocess.check_output(["git", *args], cwd=REPO, text=True).strip()

    require(not git("status", "--porcelain"), "package a clean commit")
    candidate = git("rev-parse", "HEAD")
    graph = tomllib.loads((REPO / "policy/release-graph.toml").read_text("utf-8"))
    names = graph["ordered_crates"]
    version = tomllib.loads((REPO / "cli/Cargo.toml").read_text("utf-8"))["package"]["version"]
    channel = tomllib.loads((REPO / "rust-toolchain.toml").read_text("utf-8"))["toolchain"]["channel"]
    out.mkdir()
    target = out / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), RUSTUP_TOOLCHAIN=channel)
    mode = [] if fetch else ["--offline"]
    originals = None
    if from_local_receipt:
        originals = driver["original_packages"](from_local_receipt, candidate, git("rev-parse", "HEAD^{tree}"),
                                               version, names)
    else:
        packages = [arg for name in names for arg in ("-p", name)]
        subprocess.run(["cargo", "package", "--locked", *mode, "--no-verify", "--exclude-lockfile",
                        "--registry", "crates-io", *packages], env=env, cwd=REPO, check=True)
        require({p.stem for p in (target / "package").glob("*.crate")} ==
                {f"{name}-{version}" for name in names}, "wrong archive set")

    staged = out / "archives"
    temporary = out / "extract"
    staged.mkdir()
    temporary.mkdir()
    for name in names:
        key = f"{name}-{version}"
        archive = originals[name][0] if originals else target / "package" / f"{key}.crate"
        extract(archive, temporary, package=True, expected_root=key)
        folder = (temporary / key).rename(staged / key)
        files = {f.relative_to(folder).as_posix(): fingerprint(f)
                 for f in sorted(folder.rglob("*")) if f.is_file()}
        require((originals is not None or "Cargo.lock" not in files) and ".cargo-checksum.json" not in files,
                f"unexpected packaged lock or checksum in {key}")
        checksums = {"package": fingerprint(archive), "files": files}
        (folder / ".cargo-checksum.json").write_text(json.dumps(checksums), encoding="utf-8")
    release = driver["check_packages"](staged, candidate, version, originals)

    # Cargo vendor ignores path packages. Only this disposable resolution uses
    # paths to the normalized archives. Copy those packages separately below.
    seed = out / "seed"
    (seed / "src").mkdir(parents=True)
    (seed / "src/lib.rs").touch()
    # The temporary parser built by the installed CLI uses additional
    # features. Match parse_runner_cargo_toml without changing the starter.
    pins = (
        f'adze = {{ version = "={version}", features = ["serialization", "glr"] }}\n'
        f'adze-tool = "={version}"\n'
        f'adze-cli = "={version}"\n'
        'serde_json = { version = "1", features = ["raw_value"] }\n'
    )
    patches = "".join(f'{name} = {{ path = "../archives/{name}-{version}" }}\n' for name in names)
    (seed / "Cargo.toml").write_text(
        '[package]\nname = "starter-vendor-seed"\nversion = "0.0.0"\nedition = "2024"\n'
        'publish = false\n[workspace]\n[dependencies]\n' + pins +
        '[patch.crates-io]\n' + patches, encoding="utf-8")
    subprocess.run(["cargo", "generate-lockfile", *mode], env=env, cwd=seed, check=True)
    lock = seed / "Cargo.lock"
    rows = tomllib.loads(lock.read_text("utf-8"))["package"]
    require({p["name"] for p in rows if "source" not in p} == set(names) | {"starter-vendor-seed"}
            and not any(p["name"] in names and "source" in p for p in rows),
            "seed must use the complete candidate set exactly once")
    vendor = out / "vendor"
    subprocess.run(["cargo", "vendor", "--locked", *mode, "--versioned-dirs", str(vendor)],
                   cwd=seed, env=env, check=True, stdout=subprocess.DEVNULL)
    for folder, _ in release.values():
        shutil.copytree(folder, vendor / folder.name)
    require(git("rev-parse", "HEAD") == candidate and not git("status", "--porcelain"),
            "checkout changed during preparation")
    record = {"candidate": candidate, "tree": git("rev-parse", "HEAD^{tree}"),
              "workspace_lock": fingerprint(REPO / "Cargo.lock"), "seed_lock": fingerprint(lock),
              "packages": {name: sha for name, (_, sha) in release.items()},
              "package_first_qualified": False}
    (out / "preparation.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
    print(f"Prepared {len(release)} candidate packages at {candidate} in {vendor}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--from-local-receipt", type=Path,
                        help="trusted directory from this local release run (original .crate files)")
    parser.add_argument("--output", type=Path, required=True, help="fresh directory outside the checkout")
    parser.add_argument("--fetch", action="store_true", help="allow Cargo to fetch missing dependencies")
    try:
        args = parser.parse_args()
        prepare(args.output.resolve(), args.fetch, args.from_local_receipt)
    except (KeyError, OSError, TypeError, ValueError, subprocess.SubprocessError) as error:
        sys.exit(f"Vendor preparation failed: {error}")
