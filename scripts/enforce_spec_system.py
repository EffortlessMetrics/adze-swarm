"""Fail on the rehearsed structural rules in a fresh spec-system comparison (#919).

The comparison itself stays advisory. This reads its reports and blocks only
on rules that rehearse_spec_system.py shows failing and clearing, except those
in ADVISORY. Everything else, such as lifecycle or freshness, is printed and
never blocks. A report
that is missing, stale or incomplete blocks, because it cannot show that the
rules hold.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import subprocess
import sys

from rehearse_spec_system import CASES
import spec_system_ledger as ledger

# Two pull requests can each be right and still overlap once both have landed,
# and no pull request check reports it. Blocking here would only turn main red.
ADVISORY = {"seam_overlap"}
RULES = {layer: {code for _, kind, _, _, code, _ in CASES if kind == layer} - ADVISORY
         for layer in ("pinned", "graph")}
REPAIRS = {code: repair for _, _, _, _, code, repair in CASES}
# These graph findings mean a declaration was skipped, so the scan is partial.
PARTIAL = {"invalid_source", "empty_graph"}


def read(path: Path) -> dict:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise ValueError(f"{path.name} is missing or unreadable") from error
    if not isinstance(data, dict):
        raise ValueError(f"{path.name} is not a report")
    return data


def classify(folder: Path, commit: str) -> tuple[list[str], list[str]]:
    """Return blocking and advisory lines for one comparison directory."""
    review = read(folder / "review.json")
    source = review["source"]
    if not source or source["commit"] != commit or source["clean"] is not True:
        raise ValueError(f"The comparison does not describe a clean checkout of {commit}")
    audit, graph = read(folder / "spec-system.json"), read(folder / "spec-graph.json")
    if graph["cargo_allow_revision"] != review["revision"]:
        raise ValueError("The graph was built with a different cargo-allow revision")

    found = []
    if audit["summary"]["findings"] != len(audit["findings"]):
        raise ValueError("The pinned report has inconsistent totals")
    for item in audit["findings"]:
        code = item.get("blocking_reason") or item["kind"]
        found.append((code, item["message"], item["blocking_eligible"] is True and code in RULES["pinned"]))
    if graph["summary"]["findings"] != len(graph["findings"]):
        raise ValueError("The graph report has inconsistent totals")
    for item in graph["findings"]:
        code = item["code"]
        found.append((code, f"{item['subject']}: {item['message']}", code in RULES["graph"] | PARTIAL))

    blocking, advisory = [], []
    for code, message, blocks in found:
        line = f"{code}: {' '.join(message.split())}"
        if blocks and code in REPAIRS:
            line += f" Repair: {REPAIRS[code]}"
        (blocking if blocks else advisory).append(line)
    # The review records an inventory only after it has checked that every
    # artifact, link and support row was read. An advisory finding must not
    # hide a partial scan.
    if not blocking and not review.get("inventory"):
        raise ValueError("The comparison did not confirm full coverage. Inspect spec-system.log and review.md")
    if review["exits"].get("pinned") != 0 and not found:
        raise ValueError("The pinned command failed without a finding. Inspect spec-system.log")
    if not audit["artifacts"] or not graph["summary"]["requirements"] or not graph["summary"]["slices"]:
        raise ValueError("The comparison read no artifacts, requirements or slices")
    return blocking, advisory


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("review", type=Path, help="Directory written by review_spec_system.py")
    args = parser.parse_args()
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ledger.ROOT, text=True).strip()
    try:
        blocking, advisory = classify(args.review, commit)
    except (ValueError, KeyError, TypeError) as error:
        blocking, advisory = [f"incomplete comparison: {error}"], []
    for line in advisory:
        print(f"advisory {line}")
    for line in blocking:
        print(f"blocking {line}", file=sys.stderr)
    rules = sum(map(len, RULES.values()))
    print(f"spec-system structure: {len(blocking)} blocking and {len(advisory)} advisory results from {rules} enforced codes")
    return int(bool(blocking))


if __name__ == "__main__":
    sys.exit(main())
