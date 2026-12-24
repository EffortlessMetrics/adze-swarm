"""Rehearse each structural rule proposed for blocking enforcement (#919).

Every case copies the committed source into a scratch repository, injects one
fault, and requires the pinned check or the graph adapter to name it and exit
nonzero. The fault is then reverted and the same command must pass again.
The scratch profile uses blocking mode. The checked-in profile stays advisory.
"""
from __future__ import annotations

import argparse
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

import spec_graph
import spec_system_ledger as ledger

BOUNDARY = (
    "Rehearsal of structural rules on a scratch copy. No parser proof, enforcement change, "
    "support promotion or release decision."
)
PROFILE = ".allow/profiles/spec-system.toml"
DERIVED = ledger.OUTPUT
SPEC = "docs/specs/ADZE-SPEC-0003-canonical-parse-document.md"
SLICE = ".allow/spec-system/slices/adze-870-query-captures-v1.toml"
PEER = ".allow/spec-system/slices/adze-875-typed-diagnostics-v1.toml"


def edit(path: str, old: str, new: str, count: int = 1):
    """Replace the leading occurrences and fail if the anchor has moved."""
    def apply(root: Path) -> None:
        file = root / path
        text = file.read_text(encoding="utf-8")
        if old not in text:
            raise ValueError(f"Rehearsal anchor {old!r} is missing from {path}")
        file.write_text(text.replace(old, new, count), encoding="utf-8", newline="\n")
    return apply


def first_artifact(field: str, value: str):
    """Change one field of the first derived record, whatever it currently holds."""
    def apply(root: Path) -> None:
        file = root / DERIVED
        # The ledger header has its own status. Leave it alone.
        header, marker, records = file.read_text(encoding="utf-8").partition("[[artifact]]")
        changed, count = re.subn(rf'(?m)^{field} = "[^"]*"$', f'{field} = "{value}"', records, count=1)
        if not marker or not count:
            raise ValueError(f"No {field} field in a record of {DERIVED}")
        file.write_text(header + marker + changed, encoding="utf-8", newline="\n")
    return apply


def second_id_repeats_first(root: Path) -> None:
    file = root / DERIVED
    text = file.read_text(encoding="utf-8")
    ids = re.findall(r'(?m)^id = "([^"]*)"$', text)
    if len(ids) < 2:
        raise ValueError(f"Need two records in {DERIVED}")
    file.write_text(text.replace(f'id = "{ids[1]}"', f'id = "{ids[0]}"', 1), encoding="utf-8", newline="\n")


def hide_identity(root: Path) -> None:
    text = (root / DERIVED).read_text(encoding="utf-8")
    name, path = re.search(r'(?m)^id = "([^"]*)"\nkind = "[^"]*"\npath = "([^"]*)"$', text).groups()
    file = root / path
    file.write_text(file.read_text(encoding="utf-8").replace(name, "REMOVED-ID"), encoding="utf-8", newline="\n")


def second_owner(root: Path) -> None:
    """Give a second slice sole ownership of a path the first already owns."""
    import tomllib
    owned = tomllib.loads((root / SLICE).read_text(encoding="utf-8"))["owned_seams"][0]
    edit(PEER, "owned_seams = [", f'owned_seams = [\n    "{owned}",')(root)


# (name, layer, rule from #919, fault, expected reason or code, repair)
CASES = [
    ("profile-syntax", "pinned", "invalid profile or ledger syntax",
     edit(PROFILE, "[roots]", "[roots"), "profile_config_parse_failure",
     f"Restore valid TOML in {PROFILE}."),
    ("ledger-syntax", "pinned", "invalid profile or ledger syntax",
     edit(DERIVED, "[[artifact]]", "[[artifact]"), "doc_artifact_ledger_parse_failure",
     f"Regenerate {DERIVED} with python3 scripts/spec_system_ledger.py --write."),
    ("duplicate-id", "pinned", "duplicate artifact IDs",
     second_id_repeats_first, "duplicate_id",
     "Give each registered artifact one ID in the native registry and regenerate the view."),
    ("missing-path", "pinned", "registered path missing",
     first_artifact("path", "docs/proposals/missing-rehearsal.md"), "artifact_file_missing",
     "Point the record at the existing file or restore the file."),
    ("invalid-kind", "pinned", "invalid artifact kind or status",
     first_artifact("kind", "goal"), "invalid_artifact_kind_or_status",
     "Use a kind from the pinned vocabulary. Goals stay out of the current view."),
    ("invalid-status", "pinned", "invalid artifact kind or status",
     first_artifact("status", "implemented"), "invalid_artifact_kind_or_status",
     "Regenerate the view so native statuses map to the pinned vocabulary."),
    ("unknown-link", "pinned", "unknown linked artifact ID",
     first_artifact("linked_spec", "ADZE-SPEC-9999"), "unknown_link_target",
     "Link a registered artifact or register the target first."),
    ("identity-missing", "pinned", "artifact file missing its declared identity",
     hide_identity, "artifact_id_not_in_file",
     "State the registered ID in the artifact file."),
    ("requirement-schema", "graph", "invalid requirement or slice schema",
     edit(SPEC, 'schema_version = "1.0"', 'schema_version = "9.9"'), "invalid_requirement_block",
     "Use the pinned requirement block schema in the owning spec."),
    ("slice-schema", "graph", "invalid requirement or slice schema",
     edit(SLICE, 'generation = 1\n', 'generation = 1\nbranch = "main"\n'), "invalid_slice",
     "Remove branch, worker, queue and CI state from the slice."),
    ("unknown-requirement", "graph", "unknown requirement references",
     edit(SLICE, "ADZE-SPEC-0003#canonical-parse-product", "ADZE-SPEC-0003#no-such-requirement", -1),
     "unknown_requirement",
     "Reference an accepted requirement at its current generation."),
    ("claim-transition", "graph", "incompatible implementation, evidence or support claim transitions",
     edit(SLICE, '[support_claim]\nstate = "unchanged"', '[support_claim]\nstate = "promoted"'),
     "support_promotion_without_closure",
     "Keep support unchanged until implementation and evidence are closed and reviewed."),
    ("owned-seam-conflict", "graph", "conflicting owned seams",
     second_owner, "seam_overlap",
     "Separate the paths or declare joint work shared in both slices."),
]


def scratch(root: Path, folder: Path) -> Path:
    """Materialize HEAD as its own repository so no fault can reach the checkout."""
    tree = folder / "tree"
    tree.mkdir()
    archive = subprocess.run(["git", "archive", "--format=tar", "HEAD"], cwd=root,
                             stdout=subprocess.PIPE, check=True).stdout
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        tar.extractall(tree, filter="data")
    git = ["git", "-c", "user.name=rehearsal", "-c", "user.email=rehearsal@example.invalid",
           "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"]
    subprocess.run([*git, "init", "--quiet"], cwd=tree, check=True)
    edit(PROFILE, 'mode = "advisory"', 'mode = "blocking"')(tree)
    subprocess.run([*git, "add", "--all"], cwd=tree, check=True)
    subprocess.run([*git, "commit", "--quiet", "--no-verify", "-m", "rehearsal baseline"], cwd=tree, check=True)
    return tree.resolve()


def restore(tree: Path) -> None:
    subprocess.run(["git", "checkout", "--quiet", "--", "."], cwd=tree, check=True)
    subprocess.run(["git", "clean", "--quiet", "-fdx"], cwd=tree, check=True)
    if subprocess.check_output(["git", "status", "--porcelain"], cwd=tree):
        raise ValueError("The scratch tree did not return to its baseline")


def pinned(tool: Path, tree: Path) -> tuple[int | None, list[dict]]:
    """Run the pinned check in the scratch profile's own mode, without an override."""
    report = tree.parent / "check.json"
    report.unlink(missing_ok=True)
    try:
        code = subprocess.run(
            [tool, "check", "--profile", "spec-system", "--format", "json", "--output", report],
            cwd=tree, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode
    except OSError:
        return None, []
    try:
        data = json.loads(report.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return code, []
    if Path(data["source_tree_root"]).resolve() != tree:
        raise ValueError("The pinned check read a different source tree")
    if bool(code) != bool(data["failed"]):
        raise ValueError("The pinned exit status disagrees with its report")
    # An unreadable profile reports the default mode and still fails.
    if not code and data.get("mode") != "blocking":
        raise ValueError("The pinned check passed without the scratch blocking mode")
    return code, [{"code": f.get("blocking_reason") or f["kind"], "message": f["message"]}
                  for f in data["findings"] if f.get("blocking_eligible")]


def graph(adapter: Path, tree: Path, revision: str) -> tuple[int | None, list[dict]]:
    try:
        report, _ = spec_graph.inspect(tree, adapter, revision)
    except OSError:
        return None, []
    found = [{"code": f["code"], "message": f["message"]} for f in report["findings"]]
    return int(bool(found)), found


def rehearse(tree: Path, checks: dict, cases=CASES) -> tuple[list[dict], list[str]]:
    results, repairs = [], []
    for layer, check in checks.items():
        code, found = check(tree)
        if code != 0 or found:
            repairs.append(f"The {layer} baseline is not clean. Fix the source before rehearsing.")
    for name, layer, rule, fault, expected, repair in cases:
        fault(tree)
        code, found = checks[layer](tree)
        codes = sorted({item["code"] for item in found})
        restore(tree)
        replay, after = checks[layer](tree)
        row = {
            "case": name, "layer": layer, "rule": rule, "exit": code, "expected": expected, "codes": codes,
            "message": found[0]["message"].strip().splitlines()[0] if found else None,
            "repair": repair, "replay_exit": replay, "replay_findings": len(after),
        }
        row["detected"] = bool(code) and expected in codes and replay == 0 and not after
        if not row["detected"]:
            repairs.append(f"{name} was not detected, named and cleared. Inspect rehearsal.json.")
        results.append(row)
    return results, repairs


def save(out: Path, report: dict) -> None:
    report["status"] = "review" if report["work_items"] else "rehearsed"
    report["schema"] = "adze.spec-system-rehearsal.v1"
    (out / "rehearsal.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    lines = [f"## Spec-system rule rehearsal ({report['status']})", "", BOUNDARY, ""]
    if source := report["source"]:
        state = "clean" if source["clean"] else "modified"
        lines.append(f"- Committed source {source['commit']} (tree {source['tree']}) from a {state} checkout.")
    lines.append(f"- Requested cargo-allow {report['revision'] or 'unknown'}. "
                 f"Observed {report.get('version', 'no verified version')}.")
    if "missing_tool" in report:
        control = report["missing_tool"]
        lines.append(f"- An absent tool gave exit {control['exit']} and {control['findings']} findings, "
                     "so it cannot pass as a clean result.")
    lines.extend(["", "| Rule | Case | Layer | Exit | Finding | Replay exit | Detected |",
                  "| --- | --- | --- | --- | --- | --- | --- |"])
    for row in report["cases"]:
        lines.append(f"| {row['rule']} | {row['case']} | {row['layer']} | {row['exit']} | "
                     f"{', '.join(row['codes']) or 'none'} | {row['replay_exit']} | "
                     f"{'yes' if row['detected'] else 'no'} |")
    lines.append("")
    lines.extend(f"- {item}" for item in report["work_items"])
    summary = "\n".join(lines) + "\n"
    (out / "rehearsal.md").write_text(summary, encoding="utf-8")
    print(summary, end="")


def collect(root: Path, out: Path) -> int:
    if any(out.iterdir()):
        raise ValueError("Use an empty output directory")
    repairs: list[str] = []
    report = {"claim_boundary": BOUNDARY, "source": None, "revision": None, "cases": [], "work_items": repairs}
    try:
        def git(*args):
            return subprocess.check_output(["git", *args], cwd=root, text=True).strip()
        commit, tree_id = git("rev-parse", "HEAD", "HEAD^{tree}").splitlines()
        clean = not git("status", "--porcelain", "--untracked-files=all")
        report["source"] = {"commit": commit, "tree": tree_id, "clean": clean}
        if not clean:
            repairs.append("Use a clean checkout. The rehearsal reads the committed source only.")
        script = (root / "scripts/spec-system.sh").read_text(encoding="utf-8")
        pins = re.findall(r"^revision=([0-9a-f]{40})$", script, re.MULTILINE)
        if len(pins) != 1:
            raise ValueError("Expected one source revision in scripts/spec-system.sh")
        revision = report["revision"] = pins[0]
        # Build the pinned tool and adapter through the one reviewed entry point.
        with (out / "bootstrap.log").open("w", encoding="utf-8") as log:
            status = subprocess.run(["bash", "scripts/spec-system.sh"], cwd=root,
                                    stdout=log, stderr=subprocess.STDOUT).returncode
        if status != 0:
            raise ValueError(f"scripts/spec-system.sh exited with {status}. Inspect bootstrap.log")
        text = (out / "bootstrap.log").read_text(encoding="utf-8", errors="replace")
        version = re.search(rf"^cargo-allow source {revision}\n(cargo-allow \S+)$", text, re.MULTILINE)
        if not version:
            raise ValueError("Could not verify the pinned build in bootstrap.log")
        report["version"] = version[1]
        source = Path(os.environ.get("ADZE_CARGO_ALLOW_SOURCE") or root / spec_graph.REPORTS / f"source-{revision}")
        tool = source.resolve() / "target/debug" / ("cargo-allow.exe" if os.name == "nt" else "cargo-allow")
        adapter = root / spec_graph.ADAPTER
        with tempfile.TemporaryDirectory(prefix="adze-spec-rehearsal-") as folder:
            tree = scratch(root, Path(folder))
            checks = {"pinned": lambda t: pinned(tool, t), "graph": lambda t: graph(adapter, t, revision)}
            report["cases"], found = rehearse(tree, checks)
            repairs.extend(found)
            code, items = pinned(Path(folder) / "absent-cargo-allow", tree)
            report["missing_tool"] = {"exit": code, "findings": len(items)}
            if code is not None:
                repairs.append("An absent tool must be reported as unavailable.")
        if git("rev-parse", "HEAD") != commit or (not git("status", "--porcelain", "--untracked-files=all")) != clean:
            repairs.append("The source changed during the rehearsal. Rerun on one clean checkout.")
    except (OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.SubprocessError) as error:
        repairs.append(f"Rehearsal incomplete. {error}")
    save(out, report)
    return int(bool(repairs))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, help="Existing empty directory, defaults to a new directory under target")
    args = parser.parse_args()
    (ledger.ROOT / "target").mkdir(exist_ok=True)
    folder = args.out or Path(tempfile.mkdtemp(prefix="spec-rehearsal-", dir=ledger.ROOT / "target"))
    print(f"Spec-system rehearsal directory {folder}", flush=True)
    sys.exit(collect(ledger.ROOT, folder))
