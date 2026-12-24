"""Link the Adze adapter to the libraries from this cargo-allow build."""
from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib

EXE = ".exe" if os.name == "nt" else ""


def libraries(tree: Path, messages) -> dict[str, Path]:
    """Use Cargo's outputs, never glob potentially stale rlibs in a shared target."""
    tree = tree.resolve()
    debug = tree / "target/debug"
    lock = tomllib.loads((tree / "Cargo.lock").read_text(encoding="utf-8"))
    json_ids = {
        f"{pkg['source']}#serde_json@{pkg['version']}"
        for pkg in lock["package"] if pkg["name"] == "serde_json"
    }
    libs = {}
    binary = None
    finished = False
    for raw in messages:
        if finished:
            raise ValueError("unexpected Cargo output after build-finished")
        message = json.loads(raw)
        if message["reason"] == "build-finished":
            if message["success"] is not True:
                raise ValueError("cargo-allow build failed")
            finished = True
        if message["reason"] != "compiler-artifact":
            continue
        target = message["target"]
        name = target["name"]
        if name == "cargo-allow" and "bin" in target["kind"]:
            if (binary or Path(message["manifest_path"]).resolve() != tree / "crates/cargo-allow/Cargo.toml"
                    or Path(message["executable"]).resolve() != debug / f"cargo-allow{EXE}"):
                raise ValueError("unexpected cargo-allow executable or manifest")
            binary = message["executable"]
        if name not in {"allow_policy", "serde_json"} or "lib" not in target["kind"]:
            continue
        if name == "allow_policy":
            package = tree / "crates/allow-policy"
            if (Path(message["manifest_path"]).resolve() != package / "Cargo.toml"
                    or Path(target["src_path"]).resolve() != package / "src/lib.rs"):
                raise ValueError("allow_policy does not come from the pinned checkout")
        else:
            # The pin uses the default target features. Its build dependency
            # uses preserve_order and a distinct, incompatible serde_core.
            if set(message["features"]) != {"default", "std"}:
                continue
            if message["package_id"] not in json_ids:
                raise ValueError("serde_json does not match cargo-allow's lockfile")
        candidates = [Path(p).resolve() for p in message["filenames"] if p.endswith(".rlib")]
        if name in libs or len(candidates) != 1:
            raise ValueError(f"expected one Cargo rlib for {name}")
        lib = candidates[0]
        if lib.parent != debug / "deps" or not lib.name.startswith(f"lib{name}-") or not lib.is_file():
            raise ValueError(f"invalid {name} artifact {lib}")
        libs[name] = lib
    if not finished or not binary or not Path(binary).is_file() or set(libs) != {"allow_policy", "serde_json"}:
        raise ValueError("incomplete pinned build, expected cargo-allow, allow_policy and serde_json")
    return libs


def build(tree: Path, out: Path, messages) -> None:
    libs = libraries(tree, messages)
    source = Path(__file__).with_name("spec_graph.rs")
    name = f"spec-graph-adapter{EXE}"
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        adapter = Path(tmp) / name
        subprocess.run([
            "rustc", "--edition=2024", source, "-o", adapter,
            "-L", f"dependency={libs['allow_policy'].parent}",
            "--extern", f"allow_policy={libs['allow_policy']}",
            "--extern", f"serde_json={libs['serde_json']}",
        ], check=True)
        adapter.replace(out / name)


if __name__ == "__main__":
    try:
        build(Path(sys.argv[1]), Path(sys.argv[2]), sys.stdin.buffer)
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        sys.exit(f"Could not build the pinned spec graph adapter. {error}")
