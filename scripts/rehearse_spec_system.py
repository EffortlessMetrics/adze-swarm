"""Rehearse each structural rule proposed for blocking enforcement (#919).

Every case copies the committed source into a scratch repository, injects one
fault, and requires the pinned check or the graph adapter to name it and exit
nonzero. The fault is then reverted and the same command must return to its
starting result, which may hold ADVISORY findings and nothing else.
The scratch profile uses blocking mode. The checked-in profile stays advisory.
"""
from __future__ import annotations

import argparse
from collections import Counter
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
import tomllib

import spec_graph
import spec_system_ledger as ledger

BOUNDARY = (
    "Rehearsal of structural rules on a scratch copy. No parser proof, enforcement change, "
    "support promotion or release decision."
)
# Two pull requests can each be right and still overlap once both have landed,
# and no pull request check reports it. Blocking here would only turn main red.
ADVISORY = {"seam_overlap"}
PROFILE = ".allow/profiles/spec-system.toml"
DERIVED = ledger.OUTPUT
SPEC = "docs/specs/ADZE-SPEC-0003-canonical-parse-document.md"
SLICE = ".allow/spec-system/slices/adze-870-query-captures-v1.toml"
PEER = ".allow/spec-system/slices/adze-875-typed-diagnostics-v1.toml"


def scratch_file(root: Path, path: str) -> Path:
    """Only touch tracked regular files in this disposable repository."""
    check_scratch(root)
    rel = Path(path)
    file = root / rel
    if (rel.is_absolute() or not rel.parts or rel.as_posix() != path or "\\" in path or ":" in path
            or any(part in ("..", ".git") for part in rel.parts)
            or file.resolve() != file or not file.is_file()
            or subprocess.check_output(["git", "--literal-pathspecs", "ls-files", "-z", "--", path],
                                       cwd=root) != os.fsencode(path) + b"\0"):
        raise ValueError(f"Expected a tracked scratch file. Got {path!r}")
    return file


def edit(path: str, old: str, new: str, count: int = 1):
    """Replace the leading occurrences and fail if the anchor has moved."""
    def apply(root: Path) -> None:
        file = scratch_file(root, path)
        text = file.read_text(encoding="utf-8")
        if old not in text:
            raise ValueError(f"Rehearsal anchor {old!r} is missing from {path}")
        file.write_text(text.replace(old, new, count), encoding="utf-8", newline="\n")
    return apply


def first_artifact(field: str, value: str):
    """Change one field of the first derived record, whatever it currently holds."""
    def apply(root: Path) -> None:
        file = scratch_file(root, DERIVED)
        # The ledger header has its own status. Leave it alone.
        header, marker, records = file.read_text(encoding="utf-8").partition("[[artifact]]")
        changed, count = re.subn(rf'(?m)^{field} = "[^"]*"$', f'{field} = "{value}"', records, count=1)
        if not marker or not count:
            raise ValueError(f"No {field} field in a record of {DERIVED}")
        file.write_text(header + marker + changed, encoding="utf-8", newline="\n")
    return apply


def second_id_repeats_first(root: Path) -> None:
    file = scratch_file(root, DERIVED)
    text = file.read_text(encoding="utf-8")
    ids = re.findall(r'(?m)^id = "([^"]*)"$', text)
    if len(ids) < 2:
        raise ValueError(f"Need two records in {DERIVED}")
    file.write_text(text.replace(f'id = "{ids[1]}"', f'id = "{ids[0]}"', 1), encoding="utf-8", newline="\n")


def hide_identity(root: Path) -> None:
    text = scratch_file(root, DERIVED).read_text(encoding="utf-8")
    records = tomllib.loads(text)["artifact"]
    if not records:
        raise ValueError("Expected a first artifact in the scratch ledger")
    edit(records[0]["path"], records[0]["id"], "REMOVED-ID", -1)(root)


def second_owner(root: Path) -> None:
    """Give a second slice sole ownership of a path the first already owns."""
    owned = tomllib.loads(scratch_file(root, SLICE).read_text(encoding="utf-8"))["owned_seams"][0]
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


def check_environment() -> None:
    """Inherited repository overrides defeat isolation even with an explicit cwd."""
    for key in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR",
                "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_IMPLICIT_WORK_TREE",
                "GIT_PREFIX", "GIT_SHALLOW_FILE", "GIT_GRAFT_FILE", "GIT_REPLACE_REF_BASE",
                "GIT_CONFIG_PARAMETERS", "GIT_CONFIG_COUNT", "GIT_CONFIG"):
        if key in os.environ:
            raise ValueError(f"Run the rehearsal outside a Git operation. Unset {key}.")


def blobs(root: Path, revision: str) -> list[bytes]:
    """Compare names, modes and blob IDs. git archive excludes submodule contents."""
    entries = subprocess.check_output(["git", "ls-tree", "-rz", revision], cwd=root).split(b"\0")
    return [entry for entry in entries if entry and not entry.startswith(b"160000 ")]


def check_scratch(tree: Path) -> None:
    check_environment()
    marker = tree.parent / "scratch-root"
    if tree.name != "tree" or tree != tree.resolve() or not marker.is_file() or not (tree / ".git").is_dir():
        raise ValueError("Expected an isolated scratch repository")
    top, git_dir = subprocess.check_output(
        ["git", "rev-parse", "--show-toplevel", "--absolute-git-dir"], cwd=tree, text=True).splitlines()
    if (Path(top).resolve() != tree or Path(git_dir).resolve() != tree / ".git"
            or marker.read_text(encoding="utf-8") != str(tree)):
        raise ValueError("Git did not select the scratch repository")


def scratch(root: Path, folder: Path) -> Path:
    """Materialize HEAD as its own repository so no fault can reach the checkout."""
    check_environment()
    tree = folder.resolve() / "tree"
    tree.mkdir()
    archive = subprocess.run(["git", "archive", "--format=tar", "HEAD"], cwd=root,
                             stdout=subprocess.PIPE, check=True).stdout
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        tar.extractall(tree, filter="data")
    git = ["git", "-c", "user.name=rehearsal", "-c", "user.email=rehearsal@example.invalid",
           "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"]
    subprocess.run([*git, "init", "--quiet"], cwd=tree, check=True)
    with (tree.parent / "scratch-root").open("x", encoding="utf-8") as marker:
        marker.write(str(tree))
    check_scratch(tree)
    # Force staging only in the newly created archive. Some committed
    # sources also match today's ignore rules and must survive cleanup.
    subprocess.run([*git, "add", "--force", "--all"], cwd=tree, check=True)
    staged = subprocess.check_output([*git, "write-tree"], cwd=tree, text=True).strip()
    if blobs(tree, staged) != blobs(root, "HEAD"):
        raise ValueError("The scratch archive differs from committed source files")
    edit(PROFILE, 'mode = "advisory"', 'mode = "blocking"')(tree)
    subprocess.run([*git, "add", "--", PROFILE], cwd=tree, check=True)
    subprocess.run([*git, "commit", "--quiet", "--no-verify", "-m", "rehearsal baseline"], cwd=tree, check=True)
    return tree.resolve()


def restore(tree: Path) -> None:
    check_scratch(tree)
    subprocess.run(["git", "checkout", "--quiet", "--", "."], cwd=tree, check=True)
    subprocess.run(["git", "clean", "--quiet", "-fdx"], cwd=tree, check=True)
    if subprocess.check_output(["git", "status", "--porcelain"], cwd=tree):
        raise ValueError("The scratch tree did not return to its baseline")


def read_report(path: Path) -> dict:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(data, dict):
            return data
    except (OSError, ValueError):
        pass
    raise ValueError(f"Missing or unreadable fresh report {path.name}")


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
    data = read_report(report)
    if (code not in (0, 1) or data["failed"] is not bool(code)
            or data["status"] != ("failed" if code else "passed")
            or data["schema_version"] != 1 or data["tool"] != "cargo-allow"
            or (data["profile"], data["command"]) != ("spec-system", "check")
            or Path(data["source_tree_root"]).resolve() != tree):
        raise ValueError("The pinned check, exit status or scratch source disagrees with its report")
    findings = data["findings"]
    eligible = [{"code": f.get("blocking_reason") or f["kind"], "message": f["message"]}
                for f in findings if f["blocking_eligible"] is True]
    summary = data["summary"]
    if (summary["findings"] != len(findings)
            or summary["blocking_eligible_findings"] != len(eligible)
            or summary["advisory_findings"] != len(findings) - len(eligible)
            or bool(code) != bool(eligible) or (not code and findings)):
        raise ValueError("The pinned check has inconsistent findings or totals")
    # An unreadable profile reports the default mode and still fails.
    bad_profile = any(item["code"] == "profile_config_parse_failure" for item in eligible)
    if data["mode"] != ("advisory" if bad_profile else "blocking"):
        raise ValueError("The pinned check did not use the scratch profile mode")
    if not code:
        # Syntax faults may prevent loading the ledger. Every clean baseline
        # and replay must have read the complete current graph and support rows.
        try:
            rows = tomllib.loads(ledger.render(tree))["artifact"]
            ledger.verify_report(tree, data, rows, "check")
        except (OSError, KeyError, TypeError, AttributeError, ValueError) as exc:
            raise ValueError(f"Incomplete clean pinned report. {exc}") from exc
    return code, eligible


def graph(adapter: Path, tree: Path, revision: str) -> tuple[int, list[dict]]:
    """Record the command's own exit, then verify both fresh reports with the pinned adapter."""
    local = tree / spec_graph.ADAPTER
    local.parent.mkdir(exist_ok=True, parents=True)
    shutil.copy2(adapter, local)
    paths = [local.parent / name for name in ("spec-graph.json", "spec-graph-worklist.json")]
    for path in paths:
        path.unlink(missing_ok=True)
    code = subprocess.run(
        [sys.executable, "-B", "scripts/spec_graph.py", revision], cwd=tree,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode
    report, worklist = map(read_report, paths)
    expected = spec_graph.inspect(tree, adapter, revision)
    if json.dumps((report, worklist), sort_keys=True) != json.dumps(expected, sort_keys=True):
        raise ValueError("Graph reports differ from a fresh inspection of the scratch source")
    found = [{"code": f["code"], "message": f["message"]} for f in report["findings"]]
    if code not in (0, 1) or bool(code) != bool(found):
        raise ValueError("The graph exit status disagrees with its reports")
    return code, found


def added(found: list[dict], start: list[dict]) -> list[dict]:
    """Return the findings that the starting tree did not already have."""
    left = Counter((item["code"], item["message"]) for item in start)
    new = []
    for item in found:
        key = item["code"], item["message"]
        if left[key]:
            left[key] -= 1
        else:
            new.append(item)
    return new


def rehearse(tree: Path, checks: dict, cases=CASES) -> tuple[list[dict], list[str], dict]:
    results, repairs, baseline = [], [], {}
    for layer, check in checks.items():
        code, found = baseline[layer] = check(tree)
        if code != int(bool(found)) or any(item["code"] not in ADVISORY for item in found):
            repairs.append(f"The {layer} baseline is not clean. Fix the source before rehearsing.")
    baseline_clean = not repairs
    for name, layer, rule, fault, expected, repair in cases:
        start_code, start = baseline[layer]
        fault(tree)
        code, found = checks[layer](tree)
        new = added(found, start)
        codes = sorted({item["code"] for item in new})
        message = next((item["message"].strip() for item in new if item["code"] == expected), "")
        restore(tree)
        replay, after = checks[layer](tree)
        restored = replay == start_code and not added(after, start) and not added(start, after)
        row = {
            "case": name, "layer": layer, "rule": rule, "exit": code, "expected": expected, "codes": codes,
            "message": message.splitlines()[0] if message else None,
            "repair": repair, "replay_exit": replay, "replay_findings": len(after),
        }
        row["detected"] = baseline_clean and code == 1 and bool(message) and restored
        if not row["detected"]:
            repairs.append(f"{name} was not detected, named and cleared. Inspect rehearsal.json.")
        results.append(row)
    return results, repairs, {layer: {"exit": code, "findings": found} for layer, (code, found) in baseline.items()}


def save(out: Path, report: dict) -> None:
    if not report["work_items"]:
        complete = (
            report["source"] and report["source"]["clean"] and report["revision"] and report.get("version")
            and report.get("missing_tool") == {"exit": None, "findings": 0}
            and len(report["cases"]) == len(CASES) > 0
            and set(report.get("baseline", ())) == {"pinned", "graph"}
            and all(item["code"] in ADVISORY for start in report["baseline"].values() for item in start["findings"])
            and all(
                row["case"] == name and row["layer"] == layer and row["detected"]
                and row["exit"] == 1 and expected in row["codes"] and row["message"]
                and row["replay_exit"] == report["baseline"][layer]["exit"]
                and row["replay_findings"] == len(report["baseline"][layer]["findings"])
                for row, (name, layer, _, _, expected, _) in zip(report["cases"], CASES)
            )
        )
        if not complete:
            report["work_items"].append("The rehearsal lacks a complete set of verified cases and controls.")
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
    if known := [item for start in report.get("baseline", {}).values() for item in start["findings"]]:
        lines.append(f"- The source started with {len(known)} known findings: "
                     f"{', '.join(sorted({item['code'] for item in known}))}. "
                     "Each case must add its own finding, and each replay must return to this list.")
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
        check_environment()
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
        # Exit 1 may only report findings, which the baselines below inspect.
        # A failed build prints no version and stops there.
        if status not in (0, 1):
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
            report["cases"], found, report["baseline"] = rehearse(tree, checks)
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
