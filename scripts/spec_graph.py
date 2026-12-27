"""Adze's working-tree view of the pinned cargo-allow requirements and slices.

The Rust adapter owns parsing, graph compilation and promotion validation.
Adze supplies artifact identities, ownership rules and the reporting boundary.
"""
from __future__ import annotations

import argparse
from collections import defaultdict
import hashlib
from itertools import combinations
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib

from spec_system_ledger import OUTPUT

SLICES = Path(".allow/spec-system/slices")
REPORTS = Path("target/cargo-allow")
ADAPTER = REPORTS / ("spec-graph-adapter.exe" if os.name == "nt" else "spec-graph-adapter")
BOUNDARY = (
    "Structural source check only. The pinned validator checks for a nonempty receipt "
    "reference and cannot authenticate evidence. No product proof execution, implementation "
    "closure, support promotion or release authorization."
)
# Two pull requests can each be right and still overlap once both have landed,
# and no pull request check reports it. Blocking here would only turn main red.
ADVISORY = {"seam_overlap"}


def sources(root: Path) -> tuple[dict, dict, dict, list]:
    """Bind each block to the identity in the verified current artifact ledger."""
    hashes = {}
    findings = []

    def invalid(path, message):
        findings.append({"code": "invalid_source", "subject": path.as_posix(), "message": message})

    def read(path):
        source = root / path
        try:
            if source.resolve() != source or not source.is_file():
                raise ValueError("Expected a regular file in the working tree")
            data = source.read_bytes()
            hashes[path.as_posix()] = hashlib.sha256(data).hexdigest()
            return data.decode("utf-8")
        except (OSError, RuntimeError, ValueError) as error:
            invalid(path, str(error))
            return None

    registry = tomllib.loads(read(Path(OUTPUT)) or "")
    specs = {}
    for entry in registry.get("artifact", []):
        if entry["kind"] == "spec":
            if entry["path"] in specs:
                invalid(Path(entry["path"]), "Multiple spec IDs use this path")
            specs[entry["path"]] = entry
    docs = {}
    for file in sorted((root / "docs/specs").rglob("*.md")):
        path = file.relative_to(root)
        text = read(path)
        if text is None:
            continue
        # Let the pin diagnose malformed or repeated fences. README contains
        # an illustrative TOML table without the normative fence.
        if not (re.search(r"(?im)^\s*[`~]{3,}.*cargo-allow-requirement", text)
                or (file.name != "README.md" and "[[requirement]]" in text)):
            continue
        spec = specs.get(path.as_posix())
        if not spec or spec["status"] != "accepted":
            invalid(path, "Requirements must belong to a registered accepted spec")
            continue
        statuses = [line for line in text.splitlines()[:10] if line.startswith("Status:")]
        if not text.startswith(f"# {spec['id']}:") or statuses != ["Status: accepted"]:
            invalid(path, f"Declare {spec['id']} and Status: accepted")
            continue
        docs[path.as_posix()] = (spec["id"], text)

    folder = root / SLICES
    slices = {}
    if folder.resolve() != folder or (folder.exists() and not folder.is_dir()):
        invalid(SLICES, "Expected a working-tree directory")
    elif folder.exists():
        for file in sorted(folder.iterdir()):
            path = file.relative_to(root)
            if path.suffix != ".toml":
                invalid(path, "Expected a TOML slice")
                continue
            text = read(path)
            if text is not None:
                slices[path.as_posix()] = text
    return docs, slices, hashes, findings


def seam_key(root: Path, path: str) -> tuple[str, ...]:
    """Compare path components, including aliases on case-insensitive hosts."""
    parts = path.split("/")
    if (any(p in ("", ".", "..") or p.strip() != p or p.endswith(".") for p in parts)
            or re.search(r'[\\:*?"<>|\[\]\x00-\x1f]', path)
            or (root / path).resolve() != root / path):
        raise ValueError(f"use a normalized repository-relative file or directory, got {path!r}")
    return tuple(p.casefold() for p in parts)


def slice_findings(root: Path, graph: dict) -> list[dict]:
    findings = []
    seams = []
    requirements = graph["graph"]["requirements"]

    def reject(code, subject, message):
        findings.append({"code": code, "subject": subject, "message": message})

    for source, item in graph["slices"].items():
        issue = re.fullmatch(r"issue:([1-9][0-9]*)", item["source_issue"])
        if not issue or not re.fullmatch(
                rf"adze\.slice\.{issue[1]}\.[a-z0-9][a-z0-9._-]*\.v[1-9][0-9]*", item["id"]):
            reject("slice_identity", source, "Match adze.slice.<issue>.<slug>.v1 to source_issue issue:<number>")
        for field in ("non_goals", "return_conditions", "owned_seams"):
            if not item[field] or not all(s.strip() for s in item[field]):
                reject("empty_scope", source, f"Declare nonempty {field}")
        ids = {delta["requirement_id"] for delta in item["requirement_delta"]}
        if item["design_reference"] not in ids:
            reject("unlinked_design", source, "design_reference must name a requirement in requirement_delta")
        for name in sorted(ids):
            if name in requirements and requirements[name]["status"] != "accepted":
                reject("inactive_requirement", source, f"{name} must be an accepted requirement")

        # The pin checks only a nonempty receipt string. This structural
        # adapter has no authority to endorse evidence, implementation or support.
        if (item["implementation_claim"] != {"status": "outstanding", "seams": []}
                or item["evidence"] != {"state": "outstanding", "receipt": None}
                or item["support_claim"] != {"state": "unchanged", "claim": None}):
            reject("unsupported_claim", source,
                   "Keep implementation and evidence outstanding and support unchanged. "
                   "The structural check cannot validate a receipt or promotion.")
        for kind in ("owned", "shared", "forbidden"):
            for path in item[f"{kind}_seams"]:
                try:
                    key = seam_key(root, path)
                except (OSError, RuntimeError, ValueError) as error:
                    reject("invalid_seam", source, str(error))
                else:
                    seams.append((source, kind, path, key))

    for (a, kind, path, key), (b, other, second, peer) in combinations(seams, 2):
        # Another slice can explicitly forbid our own area. Shared paths
        # coordinate work only if neither participant claims sole ownership.
        if a != b and ("forbidden" in (kind, other) or "owned" not in (kind, other)):
            continue
        depth = min(len(key), len(peer))
        if key[:depth] == peer[:depth]:
            reject("seam_overlap", a, f"{kind} {path} overlaps {other} {second} in {b}. "
                   "Separate the paths or declare joint work shared in both slices.")
    return findings


def inspect(root: Path, adapter: Path, revision: str) -> tuple[dict, dict]:
    docs, files, inputs, findings = sources(root)
    process = subprocess.run([adapter], input=json.dumps([docs, files]).encode(),
                             stdout=subprocess.PIPE, check=True)
    result = json.loads(process.stdout)
    if result["cargo_allow_revision"] != revision:
        raise ValueError("adapter was built against a different cargo-allow pin")
    compiled = result["graph"]
    findings.extend(result["findings"] + compiled["diagnostics"] + slice_findings(root, result))
    if not compiled["requirements"]:
        findings.append({"code": "empty_graph", "subject": "docs/specs",
                         "message": "No normative requirements were parsed"})
    referenced_by = defaultdict(list)
    for name, item in compiled["slices"].items():
        for req in item["requirement_ids"]:
            referenced_by[req].append(name)
    # Do not treat a stale, duplicate or malformed edge as implementation coverage.
    work = [{"kind": "repair", **finding} for finding in findings]
    sound = all(finding["code"] in ADVISORY for finding in findings)
    for name, node in compiled["requirements"].items():
        if sound and node["status"] == "accepted":
            work.append({
                "kind": "implementation_outstanding" if referenced_by[name] else "unreferenced_requirement",
                "requirement_id": name, "generation": node["generation"],
                "slice_ids": referenced_by[name], "path": node["source"]["path"],
            })
    meta = {
        "cargo_allow_revision": revision, "source_view": "working_tree",
        "source_tree_root": str(root), "snapshot_id": compiled["snapshot_id"],
        "inputs_sha256": hashlib.sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest(),
        "claim_boundary": BOUNDARY, "status": "failed" if findings else "passed",
        "summary": {"documents": len(result["documents"]), "requirements": len(compiled["requirements"]),
                    "slices": len(compiled["slices"]), "findings": len(findings), "work_items": len(work)},
    }
    report = {"schema": "adze.spec-graph.v1", **meta, **result, "inputs": inputs, "findings": findings}
    return report, {"schema": "adze.spec-graph-worklist.v1", **meta, "findings": findings, "work_items": work}


def explain(report: dict, name: str, artifact=None) -> dict:
    compiled = report["graph"]
    if artifact is not None:
        if [a["id"] for a in artifact["artifacts"]] != [name]:
            raise ValueError(f"unexpected artifact explanation for {name}")
        ids = {req for req in compiled["requirements"] if req.startswith(name + "#")}
        if not ids:
            return artifact
        kind = "spec"
    elif name in compiled["requirements"]:
        ids = {name}
        kind = "requirement"
    elif name in compiled["slices"]:
        ids = set(compiled["slices"][name]["requirement_ids"])
        kind = "slice"
    else:
        raise ValueError(f"no spec graph requirement or slice {name!r}")
    view = {
        "schema": "adze.spec-graph-explain.v1", "kind": kind, "id": name,
        "cargo_allow_revision": report["cargo_allow_revision"], "snapshot_id": report["snapshot_id"],
        "inputs_sha256": report["inputs_sha256"], "source_view": report["source_view"],
        "claim_boundary": report["claim_boundary"],
        "requirements": [
            {**req, "source": doc["source"]} for doc in report["documents"]
            for req in doc["requirements"] if req["id"] in ids
        ],
        "slices": [
            {**item, "path": path} for path, item in report["slices"].items()
            if (kind != "slice" or item["id"] == name)
            and any(delta["requirement_id"] in ids for delta in item["requirement_delta"])
        ],
    }
    return {**artifact, "spec_graph": view} if artifact is not None else view


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("revision")
    parser.add_argument("--explain")
    parser.add_argument("--artifact", action="store_true")
    args = parser.parse_args()
    root = Path.cwd().resolve()
    report, worklist = inspect(root, root / ADAPTER, args.revision)
    if args.explain is None:
        for filename, data in (("spec-graph.json", report), ("spec-graph-worklist.json", worklist)):
            (root / REPORTS / filename).write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
        print("Adze spec graph", " ".join(f"{key}={n}" for key, n in report["summary"].items()))
    for finding in report["findings"]:
        print(f"{finding['code']} in {finding['subject']}: {finding['message']}", file=sys.stderr)
    # An overlap does not change what a requirement or slice says.
    if args.explain is None and report["findings"]:
        return 1
    if any(finding["code"] not in ADVISORY for finding in report["findings"]):
        return 1
    if args.explain is not None:
        native = json.load(sys.stdin) if args.artifact else None
        print(json.dumps(explain(report, args.explain, native), indent=2))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        sys.exit(f"Could not inspect the spec graph. {error}")
