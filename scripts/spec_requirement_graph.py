#!/usr/bin/env python3
"""Use cargo-allow's pinned requirement parser and compiler on registered Adze specs."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib

from spec_system_ledger import OUTPUT, ROOT

PLAN = "docs/release/candidate-receipt-plan-0.10.0.md"


def library(receipts: list[dict], tree: Path, name: str) -> Path:
    # Select this Cargo invocation's artifacts, never files left in a target
    # directory. The host build dependency on serde_json has preserve_order,
    # unlike the library linked by the pinned policy crate.
    matches = []
    for item in receipts:
        if item.get("reason") != "compiler-artifact" or item["target"]["name"] != name:
            continue
        if name == "serde_json" and set(item["features"]) != {"default", "std"}:
            continue
        if name == "allow_policy" and Path(item["manifest_path"]).resolve() != (
            tree / "crates/allow-policy/Cargo.toml"
        ).resolve():
            continue
        matches.extend(Path(f).resolve() for f in item["filenames"] if f.endswith(".rlib"))
    deps = (tree / "target/debug/deps").resolve()
    if len(matches) != 1 or matches[0].parent != deps or not matches[0].is_file():
        raise ValueError(f"expected one current {name} library under {deps}")
    return matches[0]


def build(tree: Path, receipt: Path) -> Path:
    items = [json.loads(line) for line in receipt.read_text(encoding="utf-8").splitlines()]
    if not items or items[-1].get("reason") != "build-finished" or not items[-1].get("success"):
        raise ValueError("incomplete cargo-allow build")
    binary = receipt.parent / "adze-spec-graph"
    policy = library(items, tree, "allow_policy")
    serde = library(items, tree, "serde_json")
    subprocess.run([
        "rustc", "--edition=2024", "-Dwarnings", "-L", f"dependency={policy.parent}",
        "--extern", f"allow_policy={policy}", "--extern", f"serde_json={serde}",
        "scripts/spec_requirements.rs", "-o", str(binary),
    ], check=True)
    return binary


def plan_targets(root: Path) -> dict[str, int]:
    text = (root / PLAN).read_text(encoding="utf-8")
    heading = "## Requirement references\n"
    if text.count(heading) != 1:
        raise ValueError(f"expected one requirement reference section in {PLAN}")
    section = text.split(heading, 1)[1].split("\n## ", 1)[0]
    targets = {}
    for row in section.splitlines():
        if not row.startswith("| `"):
            continue
        match = re.fullmatch(
            r"\| `(ADZE-SPEC-\d{4}#[a-z][a-z0-9-]+)` \| ([1-9]\d*) \| #\d+(?:, #\d+)* \|",
            row,
        )
        if not match or match[1] in targets:
            raise ValueError(f"malformed or duplicate requirement reference {row}")
        targets[match[1]] = int(match[2])
    if not targets:
        raise ValueError(f"missing requirement references in {PLAN}")
    return targets


def collect(root: Path, binary: Path) -> dict:
    targets = plan_targets(root)
    specs = {key.split("#")[0] for key in targets}
    registry = tomllib.loads((root / OUTPUT).read_text(encoding="utf-8"))["artifact"]
    command = [str(binary.resolve())]
    for artifact in registry:
        if artifact["kind"] != "spec":
            continue
        name = artifact["id"]
        if name not in specs:
            continue
        path = artifact["path"]
        text = (root / path).read_text(encoding="utf-8")
        if not text.startswith(f"# {name}:") or artifact["status"] != "accepted" or (
            "\nStatus: accepted\n" not in text.split("\n## ", 1)[0]
        ):
            raise ValueError(f"requirement owner {name} must be an accepted Adze spec at {path}")
        command.extend([name, path])
    # A missing fence or bad field is diagnosed by allow-policy itself.
    output = json.loads(subprocess.check_output(command, cwd=root))
    graph = output["graph"]
    nodes = graph["requirements"]
    if graph["diagnostics"] or set(nodes) != set(targets):
        raise ValueError(f"requirement references differ from registered specs: {sorted(set(targets) ^ set(nodes))}")
    for key, generation in targets.items():
        node = nodes[key]
        if (node["id"], node["generation"], node["status"], node["claim_class"]) != (
            key, generation, "accepted", "runtime_behavior",
        ):
            raise ValueError(f"stale or ineligible reference to {key} generation {generation}")
    return output


def explain(report: dict, target: str) -> dict:
    for doc in report["documents"]:
        for req in doc["requirements"]:
            if req["id"] == target:
                return {
                    "document": doc["document_id"],
                    "source": doc["source"],
                    "requirement": req,
                    "node": report["graph"]["requirements"][target],
                    "claim_boundary": "Normative behavior only. Implementation and evidence are separate.",
                }
    raise ValueError(f"unknown registered requirement {target}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tree", type=Path)
    parser.add_argument("receipt", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--explain")
    args = parser.parse_args()
    report = collect(ROOT, build(args.tree, args.receipt))
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"Compiled {len(report['graph']['requirements'])} requirements "
          f"from {len(report['documents'])} registered specs", file=sys.stderr)
    if args.explain:
        print(json.dumps(explain(report, args.explain), indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Requirement check failed: {error}") from error
