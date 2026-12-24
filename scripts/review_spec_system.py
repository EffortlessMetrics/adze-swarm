"""Collect a fresh, advisory comparison of the native and pinned source checks."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

import spec_graph
import spec_system_ledger as ledger

REPORTS = (
    "doctor.txt", "spec-system.md", "spec-system.json", "spec-system-worklist.json",
    "spec-graph.json", "spec-graph-worklist.json",
)
NATIVE = ["cargo", "run", "--locked", "-q", "-p", "xtask", "--", "check-doc-artifacts", "--mode", "blocking"]
PINNED = ["bash", "scripts/spec-system.sh"]
BOUNDARY = "Advisory source comparison only. No parser proof, gate replacement, support promotion or release decision."


def identify(root: Path) -> dict:
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=root, text=True).strip()
    commit, tree = git("rev-parse", "HEAD", "HEAD^{tree}").splitlines()
    return {"commit": commit, "tree": tree, "clean": not git("status", "--porcelain", "--untracked-files=all")}


def run(root: Path, command: list[str], log: Path) -> int | None:
    with log.open("w", encoding="utf-8") as stream:
        try:
            return subprocess.run(command, cwd=root, stdout=stream, stderr=subprocess.STDOUT).returncode
        except OSError as error:
            print(error, file=stream)
            return None


def comparison(root: Path, out: Path, revision: str) -> dict:
    """Require real coverage even when an audit exits zero."""
    def read(name):
        report = json.loads((out / name).read_text(encoding="utf-8"))
        if not isinstance(report, dict):
            raise ValueError(f"Expected a JSON object in {name}")
        return report

    native = tomllib.loads((root / ledger.LEGACY).read_text(encoding="utf-8"))["artifact"]
    rows = tomllib.loads(ledger.render(root))["artifact"]
    check, work = read("spec-system.json"), read("spec-system-worklist.json")
    for command, report in (("check", check), ("worklist", work)):
        ledger.verify_report(root, report, rows, command)
        if (report["tool"], report["mode"]) != ("cargo-allow", "advisory"):
            raise ValueError(f"Unexpected {command} tool or mode")
        if report["summary"]["findings"] != len(report["findings"]):
            raise ValueError(f"Missing {command} findings")
    if (check["summary"], check["findings"]) != (work["summary"], work["findings"]):
        raise ValueError("Audit and worklist disagree")
    if work["summary"]["work_items"] != len(work["work_items"]):
        raise ValueError("Worklist count disagrees with its items")

    graph, tasks = read("spec-graph.json"), read("spec-graph-worklist.json")
    for key in ("cargo_allow_revision", "snapshot_id", "inputs_sha256", "source_tree_root",
                "source_view", "status", "summary", "findings"):
        if graph[key] != tasks[key]:
            raise ValueError(f"Graph and worklist disagree on {key}")
    view = graph["cargo_allow_revision"], graph["source_view"], Path(graph["source_tree_root"]).resolve()
    if view != (revision, "working_tree", root):
        raise ValueError("Graph belongs to a different tool or source")
    # Counts and input digests alone cannot detect a dropped document, a
    # substituted work item or diagnostics missing from one representation.
    expected = spec_graph.inspect(root, root / spec_graph.ADAPTER, revision)
    if json.dumps((graph, tasks), sort_keys=True) != json.dumps(expected, sort_keys=True):
        raise ValueError("Graph or worklist differs from a fresh inspection of this source")
    summary = graph["summary"]
    ids = sorted(graph["graph"]["slices"])
    if not summary["documents"] or not summary["requirements"] or not ids:
        raise ValueError("Incomplete working-tree graph")

    # Multiple named relationship fields can have the same endpoints.
    original = {(item["id"], link) for item in native for link in item["links_to"]}
    projected = {(edge["source_id"], edge["target"]) for edge in check["links"]}
    return {
        "native_artifacts": len(native), "native_link_pairs": len(original),
        "omitted_goals": sorted(item["id"] for item in native if item["kind"] == "goal"),
        "native_only_pairs": sorted(original - projected), "pinned_only_pairs": sorted(projected - original),
        "pinned_link_pairs": len(projected), "audit": check["summary"], "graph": summary,
        "audit_failed": any(item["failed"] or item["status"] != "passed" for item in (check, work)),
        "graph_status": graph["status"], "snapshot_id": graph["snapshot_id"], "inputs_sha256": graph["inputs_sha256"],
        "slice_ids": ids,
    }


def save(out: Path, report: dict) -> None:
    repairs = report["work_items"]
    status = "review" if repairs else "observed"
    report["status"] = status
    work = {key: report[key] for key in ("status", "source", "revision", "claim_boundary", "work_items")}
    for name, data in (("review", report), ("review-worklist", work)):
        data["schema"] = f"adze.spec-system-{name}.v1"
        (out / f"{name}.json").write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    lines = [f"## Spec-system comparison ({status})", "", BOUNDARY, ""]
    if source := report["source"]:
        state = "clean" if source["clean"] else "modified"
        lines.append(f"- The {state} working tree started at {source['commit']} (tree {source['tree']}).")
    else:
        lines.append("- The source revision could not be identified.")
    lines.append(f"- Requested cargo-allow {report['revision'] or 'unknown'}. "
                 f"Observed {report.get('version', 'no verified version')}.")
    for key, code in report["exits"].items():
        outcome = f"exited with {code}" if code is not None else "could not start"
        lines.append(f"- The {key} command {outcome}.")
    lines.append("")
    if info := report.get("inventory"):
        audit, graph = info["audit"], info["graph"]
        lines.extend([
            f"The native ledger has {info['native_artifacts']} artifacts. The pinned audit read "
            f"{audit['artifacts']} current artifacts and {audit['support_tier_rows']} support rows. "
            f"{len(info['omitted_goals'])} goal records remain native only.",
            f"Of {info['native_link_pairs']} native link pairs, {len(info['native_only_pairs'])} "
            f"are native only. The pinned audit has {audit['links']} named links across "
            f"{info['pinned_link_pairs']} pairs, including {len(info['pinned_only_pairs'])} pinned-only pairs.",
            f"The working tree has {graph['requirements']} requirements and {graph['slices']} slices. "
            f"The graph recorded {graph['findings']} findings and {graph['work_items']} work items.",
            "",
        ])
    lines.extend(f"- {item}" for item in repairs)
    lines.append("See review.json for the inventory difference and the recorded command logs for diagnostics.")
    summary = "\n".join(lines) + "\n"
    (out / "review.md").write_text(summary, encoding="utf-8")
    print(summary, end="")


def collect(root: Path, out: Path) -> int:
    if any(out.iterdir()):
        raise ValueError("Use an empty output directory")
    raw = root / spec_graph.REPORTS
    log = out / "spec-system.log"
    repairs = []
    report = {"claim_boundary": BOUNDARY, "source": None, "revision": None,
              "exits": {}, "work_items": repairs, "reports": []}
    try:
        report["source"] = identify(root)
        if not report["source"]["clean"]:
            repairs.append("Use a clean checkout before attributing the observations to a commit.")
        script = (root / PINNED[1]).read_text(encoding="utf-8")
        pins = re.findall(r"^revision=([0-9a-f]{40})$", script, re.MULTILINE)
        if len(pins) != 1:
            raise ValueError("Expected one source revision in scripts/spec-system.sh")
        report["revision"] = pins[0]
        # A failed bootstrap must never republish a previous successful report.
        for name in REPORTS:
            (raw / name).unlink(missing_ok=True)
        for key, command, path in (("native", NATIVE, out / "native.log"), ("pinned", PINNED, log)):
            result = run(root, command, path)
            report["exits"][key] = result
            if result != 0:
                repairs.append(f"Inspect {path.name} and rerun the {key} command.")
        for name in REPORTS:
            source = raw / name
            if not source.is_symlink() and source.is_file() and source.stat().st_size:
                shutil.copyfile(source, out / name)
                report["reports"].append(name)
        if identify(root) != report["source"]:
            repairs.append("The source changed during collection. Rerun on one clean checkout.")
        text = log.read_text(encoding="utf-8", errors="replace")
        version = re.search(rf"^cargo-allow source {pins[0]}\n(cargo-allow \S+)$", text, re.MULTILINE)
        if version:
            report["version"] = version[1]
        else:
            repairs.append("Verify the pinned checkout and build in spec-system.log.")
        missing = sorted(set(REPORTS) - set(report["reports"]))
        if missing:
            repairs.append("Missing fresh reports. Check spec-system.log for " + ", ".join(missing))
        else:
            doctor = (out / "doctor.txt").read_text(encoding="utf-8").splitlines()
            for label, expected in (("Source tree root", root), ("Profile", "spec-system"),
                                    ("Status", "passed"), ("Ready", "true")):
                if [line for line in doctor if line.startswith(label + ":")] != [f"{label}: `{expected}`"]:
                    repairs.append(f"Verify {label} in doctor.txt and restore any missing profile inputs "
                                   "such as docs/templates or .allow/imports.")
            info = comparison(root, out, pins[0])
            report["inventory"] = info
            native = (out / "native.log").read_text(encoding="utf-8", errors="replace").splitlines()
            if f"doc-artifacts: {info['native_artifacts']} artifacts registered" not in native:
                repairs.append("Reconcile the native checker count with the ledger in native.log.")
            if "doc-artifacts: all checks passed (0 warnings)" not in native:
                repairs.append("Check native.log for warnings, errors or an incomplete native check.")
            if info["audit_failed"] or info["audit"]["findings"]:
                repairs.append("Review the pinned inventory findings in spec-system-worklist.json.")
            if info["graph_status"] != "passed" or info["graph"]["findings"]:
                repairs.append("Review the structural findings in spec-graph-worklist.json.")
    except (OSError, ValueError, KeyError, TypeError, AttributeError, IndexError, subprocess.SubprocessError) as error:
        repairs.append(f"Source comparison incomplete. {error}")
    save(out, report)
    return int(bool(repairs))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, help="Existing empty directory, defaults to a new directory under target")
    args = parser.parse_args()
    (ledger.ROOT / "target").mkdir(exist_ok=True)
    folder = args.out or Path(tempfile.mkdtemp(prefix="spec-review-", dir=ledger.ROOT / "target"))
    print(f"Spec-system review directory {folder}", flush=True)
    sys.exit(collect(ledger.ROOT, folder))
