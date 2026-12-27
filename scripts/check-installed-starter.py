#!/usr/bin/env python3
"""Rehearse #880 against a local Cargo directory source, outside the checkout.

This uses the packaged CLI and libraries, an isolated offline Cargo home and a
fresh consumer target. It never publishes or changes a release qualification.
The production registry harness owns archive, install and command provenance.
See docs/release/compare-installed-starters.md for the cross-host comparison.
"""

import argparse
from functools import partial
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import stat
import subprocess
import sys
import threading
import time
import tomllib

REPO = Path(__file__).resolve().parent.parent
FIXTURE = REPO / "scripts/fixtures/package-starter/consumer.rs"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
GENERATED = (
    "test_bad_input_reports_diagnostics",
    "test_generated_parser_respects_precedence",
    "test_parse_document_exposes_recovered_document",
)
CONSUMER = (
    "clean_typed_value_and_document_agree",
    "invalid_and_recovered_syntax_do_not_return_a_prefix",
    "overflow_is_a_conversion_error_on_a_clean_tree",
)
PRECEDENCE = b"Add(Number(1), (), Mul(Number(2), (), Number(3)))\n"
SUBTRACTION = b"Sub(Number(9), (), Number(2))\n"
STARTER_PARENT = "starter λ's"
PARENT_MANIFEST = b'[workspace]\nmembers = []\nresolver = "3"\n'


def require(ok, message):
    if not ok:
        raise ValueError(message)


def fingerprint(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def check_parent(parent):
    """Inspect the enclosing workspace after each expected exit, including failures."""
    manifest = parent / "Cargo.toml"
    require({path.name for path in parent.iterdir()} <= {"Cargo.toml", "calc"}
            and manifest.is_file() and not manifest.is_symlink()
            and manifest.read_bytes() == PARENT_MANIFEST, "starter changed the parent workspace")


def expected_tests(stdout, tests):
    rows = [line for line in stdout.decode("utf-8").splitlines() if line]
    count = len(tests)
    noun = "test" if count == 1 else "tests"
    require(count > 0 and len(rows) == count + 2 and rows[0] == f"running {count} {noun}",
            f"expected one run of {count} tests")
    require(sorted(rows[1:-1]) == sorted(f"test {name} ... ok" for name in tests),
            "missing, duplicate or unexpected test result")
    require(re.fullmatch(
        rf"test result: ok\. {count} passed; 0 failed; 0 ignored; 0 measured; "
        r"0 filtered out; finished in [0-9]+(?:\.[0-9]+)?s", rows[-1]),
        "incomplete test summary")


def expected_break(stderr):
    """Require the missing operand in the generator's own cause chain."""
    lines = stderr.decode("utf-8").splitlines()
    errors = [line for line in lines if line.startswith(("error:", "error["))]
    require(len(errors) == 1 and re.fullmatch(
        r"error: failed to run custom build command for `calc v0\.1\.0 \(.+\)`", errors[0]
    ), "expected a single calc build-script failure")
    require(lines.count("  --- stderr") == 1, "missing generator stderr")
    start = lines.index("  --- stderr")
    # The generator points at the undeclared type in the authored file. The
    # line and column follow the starter template, so only their form is fixed.
    require(start > lines.index(errors[0]) and len(lines) > start + 1 and re.fullmatch(
        r"  Failed to build pure-Rust parser: src[/\\]grammar\.rs:[1-9][0-9]*:[1-9][0-9]*: "
        r"grammar `calc`, `Expr::Sub`: type `MissingOperand880` is not declared as a struct or enum "
        r"in this grammar module\. Use the exact name of a grammar struct or enum, "
        r"or set `text` or `pattern` in a single `#\[adze::leaf\(\.\.\.\)\]` to read this field from a token",
        lines[start + 1],
    ), "generator did not identify the missing subtraction operand")


def expected_parse(source, stdout, stderr, expected):
    if expected is not None:
        require(not stderr and stdout.replace(b"\r\n", b"\n") == expected,
                f"unexpected parser output for {source!r}")
        return
    if source == "1 + @":
        messages = (
            'unexpected token "@", expected one of: number at 1:5 (bytes 4..5)\n1 + @\n    ^\n'
            'unexpected end of input, expected one of: number at 1:6 (bytes 5..5)\n1 + @\n     ^\n'
        )
    else:
        require(source in ("9 - 2", "9 ~ 2"), f"unknown rejection probe {source!r}")
        tokens = '"*", "+", end' if source == "9 - 2" else '"*", "+", "-", end'
        messages = (
            f'unexpected token "{source[2]}", expected one of: {tokens} at 1:3 (bytes 2..3)\n{source}\n  ^\n'
            f'unexpected token "2", expected one of: {tokens} at 1:5 (bytes 4..5)\n{source}\n    ^\n'
        )
    require(not stdout and stderr.replace(b"\r\n", b"\n") == messages.encode("utf-8"),
            f"expected exactly two diagnostics for {source!r}")


def grammar_edits(original):
    anchor = b'        #[adze::prec_left(2)]'
    require(original.count(anchor) == 1, "starter multiplication anchor changed")
    addition = (b'        #[adze::prec_left(1)]\n'
                b'        Sub(Box<Expr>, #[adze::leaf(text = "-")] (), Box<Expr>),\n\n')

    def insert(variant):
        return original.replace(anchor, variant + anchor, 1)

    return (
        insert(addition),
        insert(addition.replace(b"Box<Expr>", b"Box<MissingOperand880>", 1)),
        insert(addition.replace(b'text = "-"', b'pattern = "[-~]"')),
    )


def evidence_file(base, relative):
    # These are trusted, freshly generated local files. Reject redirection to
    # a different run, including a symlink in an intermediate directory.
    path = base.resolve(strict=True) / relative
    require(path.is_file() and path.resolve(strict=True) == path, f"unexpected receipt file: {path}")
    return path


def require_completed(archive):
    require(archive["package_first_qualified"] is True and archive["harness_status"] == "completed_qualified"
            and archive["stage"] == "qualification" and archive["archive_preparation_complete"] is True
            and archive["error"] is None, "local archive run did not complete qualification")


def check_qualification(base, report, archive, version):
    # Reject a partial or internally inconsistent export. The release harness
    # remains responsible for deriving these predicates from the journals.
    require_completed(archive)
    qualified = json.loads(evidence_file(base, "qualification.json").read_bytes())
    require(qualified == report["qualification"] == archive["qualification"]
            and qualified.get("kind") == "local-release-qualification"
            and qualified["selected_version"] == version and qualified["package_first_qualified"] is True,
            "expected matching positive local qualifications")
    expected = {
        "clean_source_and_release_graph", "original_and_served_archives", "locked_dependency_resolution",
        "journaled_cargo_install", "compiler_image_matches_installed", "installed_cli_and_starter_execution",
        "aggregate_receipt_derived",
    }
    predicates = qualified["predicates"]
    require(len(predicates) == len(expected) and {p["id"] for p in predicates} == expected
            and all(p["derived"] is True for p in predicates), "missing or failed release predicate")


def install_artifact(base, entries, name):
    data = evidence_file(base, name).read_bytes()
    entry = {"path": name, "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
    require([item for item in entries if item["path"] == name] == [entry],
            f"{name} differs from retained install provenance")
    return data


def check_install(base, report, archive, build, target, version):
    observation = archive["installed_image_observation"]
    require((observation["requested_package"], observation["requested_version"]) == ("adze-cli", version)
            and observation["matched_after_init_exit_zero"] is True
            and observation["observed_image"] == build["installed"] and build["tracking"]["target"] == target,
            "the original install did not confirm the same CLI and host")
    served = [(row["name"], row["version"], row["served"]["sha256"]) for row in archive["archives"]]
    require(served == [(row["name"], row["version"], row["checksum"]) for row in report["crates"]],
            "registry receipt and archive inventory disagree")
    # The CLI and the starter have different dependency sets. The install
    # lock identifies exactly which archives must be in the compiler record.
    lock = json.loads(install_artifact(base, archive["install_lock_artifacts"], "install-lock/verified.json"))
    registry = archive["verified_install_index"]
    require((lock["root"], lock["version"], lock["registry"]) == ("adze-cli", version, registry)
            and build["installed_package"] == f"adze-cli {version} ({registry})"
            and lock["source"] == build["source"]
            and lock["locked_metadata_sha256"] == build["locked_metadata_sha256"],
            "CLI build differs from the selected installation lock")
    dependencies = lock["dependency_checksums"]
    require(dependencies and "adze-cli" not in dependencies, "expected the CLI's locked dependencies")
    expected = {**dependencies, "adze-cli": lock["external_root_archive_sha256"]}
    checksums = {name: checksum for name, selected, checksum in served if selected == version}
    require(len(checksums) == len(served) and build["verified_package_archives"] == expected
            and all(checksums.get(name) == sha for name, sha in expected.items()),
            "compiled packages differ from the installation lock or served archive checksums")


def retained_cli(base, candidate, tree, version, target):
    """Reuse our own local install, never an executable downloaded from a receipt."""
    exported = evidence_file(base, "receipt.json").read_bytes()
    journey = evidence_file(base, "adze-release-evidence/journey-observations.json")
    return retained_journey(journey.parent, candidate, tree, version, target, exported=exported)


def retained_journey(base, candidate, tree, version, target, *, exported=None):
    """Check the retained evidence directory. The Linux artifact starts here."""
    raw = evidence_file(base, "journey-observations.json").read_bytes()
    if exported is not None:
        require(raw == exported, "receipt differs from retained observation")
    report = json.loads(raw)
    require(report["package_first_qualified"] is True and report["source_commit"] == candidate
            and report["version"] == version and report["target"] == target,
            "expected a qualified receipt for the selected commit, version and host")
    provenance = evidence_file(base, "archive-provenance.json").read_bytes()
    archive = json.loads(provenance)
    check_qualification(base, report, archive, version)
    origin = archive["source"]
    require((origin["commit"], origin["tree"]) == (candidate, tree)
            and origin["clean_tracked_and_untracked"] is True, "expected the clean selected source")
    artifacts = archive["install_build_artifacts"]
    record = install_artifact(base, artifacts, "install/verified-build.json")
    build = json.loads(record)
    source = build["source"]
    require((source["source_commit"], source["source_tree"], source["selected_version"])
            == (candidate, tree, version), "installed CLI belongs to a different source")
    image = install_artifact(base, artifacts, "install/compiler-image.bin")
    digest = hashlib.sha256(image).hexdigest()
    installed, retained = build["installed"], build["retained"]
    require(image and retained["path"] == "install/compiler-image.bin"
            and installed["size_bytes"] == retained["bytes"] == len(image)
            and installed["sha256"] == retained["sha256"] == digest, "installed CLI bytes differ")
    check_install(base, report, archive, build, target, version)
    return image, {"receipt_sha256": hashlib.sha256(raw).hexdigest(),
                   "archive_provenance_sha256": hashlib.sha256(provenance).hexdigest(),
                   "verified_build_sha256": hashlib.sha256(record).hexdigest(),
                   "source_tree": tree, "target": target}


def original_packages(base, candidate, tree, version, names):
    """Use the original .crate archives. The served manifests pin a private registry."""
    path = evidence_file(base, "adze-release-evidence/archive-provenance.json")
    return original_archives(path.parent, candidate, tree, version, names)


def original_archives(base, candidate, tree, version, names):
    path = evidence_file(base, "archive-provenance.json")
    record = json.loads(path.read_bytes())
    source = record["source"]
    require_completed(record)
    require(record["selected_version"] == version
            and (source["commit"], source["tree"]) == (candidate, tree)
            and record["ordered_crates"] == names
            and [row["name"] for row in record["archives"]] == names,
            "archive inventory does not match the local candidate")
    result = {}
    for row in record["archives"]:
        name = row["name"]
        key = f"{name}-{version}"
        require(row["version"] == version, f"wrong version in {key}")

        def checked_file(field, expected):
            entry = row[field]
            file = evidence_file(base, expected)
            require(entry["path"] == expected and entry["bytes"] == file.stat().st_size
                    and entry["sha256"] == fingerprint(file), f"wrong {field} for {key}")
            return file

        archive = checked_file("original", f"original/{key}.crate")
        inventory = checked_file("original_members", f"metadata/{key}/original-files.json")
        files = json.loads(inventory.read_bytes())
        result[name] = (archive, {"package": row["original"]["sha256"],
                                  "files": {k: v["sha256"] for k, v in files.items()}})
    return result


def check_lock(project, metadata, vendor, packages):
    lock = tomllib.loads((project / "Cargo.lock").read_text("utf-8"))
    check_resolution(project, metadata, vendor, packages, lock, lambda name: Path(name).resolve(strict=True))


def check_resolution(project, metadata, vendor, packages, lock, manifest_path):
    """Match the package and lock records using the producing host's path rules."""
    require(manifest_path(metadata["workspace_root"]) == project, "wrong workspace root")
    root = metadata["resolve"]["root"]
    require(root and metadata["workspace_members"] == [root]
            and sum(p["id"] == root for p in metadata["packages"]) == 1,
            "expected exactly one starter root")
    observed = {}
    for package in metadata["packages"]:
        manifest = manifest_path(package["manifest_path"])
        if package["id"] == root:
            require(package["source"] is None and manifest == project / "Cargo.toml",
                    "wrong project root")
            continue
        require(package["source"] == CRATES_IO and manifest.is_relative_to(vendor),
                f"package outside the offline source: {manifest}")
        name = package["name"]
        if name in packages:
            require(name not in observed and manifest == packages[name][0] / "Cargo.toml",
                    f"wrong or duplicate selected dependency: {name}")
            observed[name] = packages[name][1]
    require(observed.keys() == packages.keys() - {"adze-cli"}, "incomplete selected dependency set")
    rows = [p for p in lock["package"] if p["name"] in packages]
    require(len(rows) == len(observed) and all(p.get("source") == CRATES_IO for p in rows)
            and {p["name"]: p.get("checksum") for p in rows} == observed,
            "Cargo.lock checksums disagree with the selected packages")


def check_packages(vendor, candidate, version, originals=None):
    graph = tomllib.loads((REPO / "policy/release-graph.toml").read_text("utf-8"))
    packages = {}
    names = graph["ordered_crates"]
    require(names and len(set(names)) == len(names), "unexpected release graph")
    for name in names:
        folder = vendor / f"{name}-{version}"
        require(folder.is_dir() and not folder.is_symlink(), f"missing {folder}")
        if originals is None:
            vcs = json.loads((folder / ".cargo_vcs_info.json").read_bytes())["git"]
            require(vcs["sha1"] == candidate and not vcs.get("dirty"), f"wrong revision in {name}")
        manifest = tomllib.loads((folder / "Cargo.toml").read_text("utf-8"))
        require((manifest["package"]["name"], manifest["package"]["version"]) == (name, version),
                f"wrong package identity in {folder}")
        require(not {"patch", "replace"}.intersection(manifest), f"overrides in {name}")
        for block in [manifest, *manifest.get("target", {}).values()]:
            for table in ("dependencies", "build-dependencies", "dev-dependencies"):
                for dep, spec in block.get(table, {}).items():
                    if isinstance(spec, dict):
                        require(not {"workspace", "path", "git", "registry"}.intersection(spec),
                                f"non-registry edge from {name} to {dep}")
                        if spec.get("package", dep) in names:
                            require(spec.get("version") == version, f"wrong {name} to {dep} version")
        checksums = json.loads((folder / ".cargo-checksum.json").read_bytes())
        require(re.fullmatch("[a-f0-9]{64}", checksums["package"]), f"missing checksum for {name}")
        members = {file.relative_to(folder).as_posix() for file in folder.rglob("*") if file.is_file()}
        if originals is not None:
            require(checksums == originals[name][1], f"vendor differs from original archive for {name}")
        require({"Cargo.toml", "Cargo.toml.orig"} <= members
                and members == set(checksums["files"]) | {".cargo-checksum.json"},
                f"incomplete file inventory for {name}")
        for relative, expected in checksums["files"].items():
            file = (folder / relative).resolve(strict=True)
            require(file.is_relative_to(folder) and fingerprint(file) == expected,
                    f"changed package member {name}/{relative}")
        packages[name] = (folder, checksums["package"])
    for folder in vendor.iterdir():
        if folder.is_dir() and folder.name.startswith("adze") and folder.name not in {
                path.name for path, _ in packages.values()}:
            other = tomllib.loads((folder / "Cargo.toml").read_text("utf-8"))
            require(other["package"]["name"] not in packages, f"competing candidate in {folder}")
    return packages


def cli_expectations(source, before_alias):
    """Describe each grammar phase independently of the captured document."""
    def digit(i):
        return (r"/\d+/", i, i + 1)

    def number(i):
        return ("Expr", i, i + 1, digit(i))

    def space(i):
        return (r"_/\s+/", i, i + 1)

    # Trees are (kind, start byte, end byte, *children). Check the two
    # identical alias inputs against independent expectations for each edit.
    problems = []
    outcome = "complete"
    if source == "1 + 2 * 3":
        product = ("Expr_Mul", 4, 9, number(4), space(5), ('"*"', 6, 7), space(7), number(8))
        addition = ("Expr_Add", 0, 9, number(0), space(1), ('"+"', 2, 3), space(3), ("Expr", 4, 9, product))
        expected = ("Expr", 0, 9, addition)
    elif source == "1 + @":
        outcome = "failed"
        expected = ("end", 4, 5)
        problems = [("@", 4, 5, ["number"], 4), ("end of input", 5, 5, ["number"], 4)]
    elif source == "9 ~ 2" and before_alias:
        outcome = "recovered"
        expected = ("Expr", 0, 5, digit(0), space(1), ("end", 2, 3), space(3), ("end", 4, 5))
        choices = ['"*"', '"+"', '"-"', 'end']
        problems = [("~", 2, 3, choices, 2), ("2", 4, 5, choices, 4)]
    else:
        require(source == "9 ~ 2", "unknown CLI rehearsal input")
        sub = ("Expr_Sub", 0, 5, number(0), space(1), ("_/[-~]/", 2, 3), space(3), number(4))
        expected = ("Expr", 0, 5, sub)

    return outcome, ("source_file", 0, len(source), expected), problems


def expected_cli_document(source, stdout, *, before_alias=False):
    """Check the installed parser against known single-line ASCII examples."""
    outcome, expected, problems = cli_expectations(source, before_alias)

    def point(column):
        return {"row": 0, "column": column}

    error_ids = {}

    def tree(node):
        kind, span, flags = node["kind"], node["range"], node["flags"]
        start, end = span["start_byte"], span["end_byte"]
        require(type(start) is int and type(end) is int
                and span["start_point"] == point(start) and span["end_point"] == point(end),
                f"wrong CLI source points on {kind}")
        require(isinstance(node["children"], list), "expected a CLI child list")
        children = [child["node"] for child in node["children"]]
        error = kind == "end"
        if error:
            require(type(node["id"]) is int and node["id"] not in error_ids.values(),
                    "expected distinct error node IDs")
            error_ids[start] = node["id"]
        has_error = error or any(child["flags"]["has_error"] for child in children)
        require(node["grammar_kind"] == kind and flags["error"] is error and flags["missing"] is False
                and flags["has_error"] is has_error and flags["extra"] is (kind == r"_/\s+/")
                and flags["terminal"] is (not children)
                and node["text"] == (None if children else source[start:end]),
                f"wrong CLI kind, text or flags on {kind} at {start}..{end}")
        return (kind, start, end, *(tree(child) for child in children))

    try:
        doc = json.loads(stdout.decode("utf-8"))
        require(doc["schema"] == "adze.document.v1" and doc["language"]["name"] == "calc"
                and doc["source"]["byte_len"] == len(source)
                and doc["metadata"]["outcome"] == outcome and type(doc["metadata"]["error_count"]) is int
                and doc["metadata"]["error_count"] == len(problems),
                f"unexpected CLI document or outcome for {source!r}")
        require(tree(doc["tree"]["root"]) == expected,
                f"unexpected CLI tree for {source!r}")
        diagnostics = doc["diagnostics"]
        require(isinstance(diagnostics, list) and len(diagnostics) == len(problems),
                f"wrong number of CLI diagnostics for {source!r}")
        for actual, (found, start, end, choices, related) in zip(diagnostics, problems):
            require(actual["found"] == found and actual["expected"] == choices
                    and actual["start_byte"] == start and actual["end_byte"] == end
                    and actual["point_range"] == {"start": point(start), "end": point(end)}
                    and actual["related_nodes"] == [error_ids[related]]
                    and actual["message"] == f"{found}; expected one of: {', '.join(choices)}",
                    f"unexpected CLI diagnostic at {start}..{end} for {source!r}")
    except (KeyError, TypeError) as error:
        raise ValueError(f"incomplete CLI document for {source!r}: {error}") from error


# Optional drivers and assertions live outside the release archives.
STARTER_INPUTS = ("scripts/fixtures/package-starter", "scripts/check-installed-starter.py")
CONFIG_INPUTS = ("samples/config-dsl", *STARTER_INPUTS)


def check_fixture_source(candidate, inputs):
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=REPO, text=True).strip()
    changed = subprocess.check_output(["git", "status", "--porcelain", "--", *inputs], cwd=REPO)
    require(head == candidate and not changed, "use the clean candidate for the selected fixtures")


def snapshot_fixtures(candidate, root, files, inputs):
    # Load the exact committed bytes, even on checkouts with automatic newline
    # conversion. Monitor both the snapshot and working files during the run.
    entries = subprocess.check_output(
        ["git", "ls-tree", "-r", "-z", "--name-only", candidate, "--", *inputs], cwd=REPO)
    for entry in entries.split(b"\0"):
        if not entry:
            continue
        name = entry.decode("utf-8")
        src = REPO / name
        dest = root / name
        files[src] = src.read_bytes()
        files[dest] = subprocess.check_output(["git", "show", f"{candidate}:{name}"], cwd=REPO)
        dest.parent.mkdir(exist_ok=True, parents=True)
        dest.write_bytes(files[dest])


def run(args):
    vendor = args.vendor.resolve(strict=True)
    out = args.output.resolve()
    require(not out.is_relative_to(REPO) and not vendor.is_relative_to(REPO),
            "vendor and output must be outside the checkout")
    require(not out.is_relative_to(vendor), "output must be separate from vendor")
    require(re.fullmatch("[0-9a-f]{40}", args.candidate), "supply the complete packaged commit")
    version = tomllib.loads((REPO / "cli/Cargo.toml").read_text("utf-8"))["package"]["version"]
    if args.measure_starter is not None:
        require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]{0,63}", args.measure_starter),
                "give --measure-starter a short runner class, e.g. developer-workstation")
    fixtures = args.with_config_dsl or args.measure_starter
    inputs = CONFIG_INPUTS if args.with_config_dsl else STARTER_INPUTS
    if fixtures:
        check_fixture_source(args.candidate, inputs)
    originals = None
    if args.from_local_receipt:
        head, tree = subprocess.check_output(["git", "rev-parse", "HEAD", "HEAD^{tree}"],
                                             cwd=REPO, text=True).splitlines()
        require(head == args.candidate, "checkout differs from the selected local receipt candidate")
        names = tomllib.loads((REPO / "policy/release-graph.toml").read_text("utf-8"))["ordered_crates"]
        originals = original_packages(args.from_local_receipt, args.candidate, tree, version, names)
    packages = check_packages(vendor, args.candidate, version, originals)
    out.mkdir()
    home = out / "cargo-home"
    home.mkdir()
    (home / "config.toml").write_text(
        '[net]\noffline = true\n[source.crates-io]\nreplace-with = "local-packages"\n'
        '[source.local-packages]\ndirectory = ' + json.dumps(str(vendor), ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CARGO_", "RUSTC", "RUSTFLAGS"))}
    toolchain = tomllib.loads((REPO / "rust-toolchain.toml").read_text("utf-8"))["toolchain"]["channel"]
    env.update(CARGO_HOME=str(home), CARGO_NET_OFFLINE="true", CARGO_BUILD_JOBS="1",
               CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_TEST_DEBUG="0",
               CARGO_INCREMENTAL="0", RUSTUP_TOOLCHAIN=toolchain, CARGO_TERM_COLOR="never")
    target = out / "target"
    parent = out / STARTER_PARENT
    parent.mkdir()
    outer = parent / "Cargo.toml"
    outer.write_bytes(PARENT_MANIFEST)
    project = parent / "calc"
    receipt = {"candidate": args.candidate, "version": version, "package_first_qualified": False,
               "parent_workspace": fingerprint(outer),
               "packages": {name: checksum for name, (_, checksum) in packages.items()},
               "commands": [], "consumer_fixture": fingerprint(FIXTURE),
               "driver": fingerprint(Path(__file__)), "platform": sys.platform}
    files = {}
    if fixtures:
        snapshot = out / ("config-source" if args.with_config_dsl else "timing-source")
        snapshot_fixtures(args.candidate, snapshot, files, inputs)

    def command(label, argv, status=0, cwd=project, *, journal=receipt["commands"], timed=False):
        print(f"[{label}] {subprocess.list2cmdline(argv)}", flush=True)
        folder = out / label
        folder.mkdir()
        stdout = folder / "stdout.bin"
        stderr = folder / "stderr.bin"
        with stdout.open("xb") as output, stderr.open("xb") as errors:
            options = dict(env=env, cwd=cwd, stdin=subprocess.DEVNULL, stdout=output, stderr=errors)
            if timed:
                # A timeout passed to wait() polls on Unix. Its sleep can dominate a cache hit.
                start = time.perf_counter_ns()
                with subprocess.Popen(argv, **options) as result:
                    deadline = threading.Timer(900, result.kill)
                    deadline.start()
                    try:
                        result.wait()
                        elapsed = time.perf_counter_ns() - start
                    finally:
                        deadline.cancel()
            else:
                result = subprocess.run(argv, **options, timeout=900, check=False)
        journal.append(dict(label=label, argv=argv, cwd=str(cwd), status=result.returncode,
                            stdout=fingerprint(stdout), stderr=fingerprint(stderr)))
        if timed:
            require(elapsed > 0, f"{label}: expected a positive duration")
            journal[-1]["wall_ns"] = elapsed
        (folder / "command.json").write_text(json.dumps(journal[-1], indent=2), "utf-8")
        require(result.returncode == status, f"{label}: exit {result.returncode}, expected {status}. See {folder}")
        require(max(stdout.stat().st_size, stderr.stat().st_size) <= 16 * 1024 * 1024,
                f"unexpectedly large output in {folder}")
        check_parent(parent)
        for file, original in files.items():
            require(file.read_bytes() == original, f"{label} changed {file}")
        return stdout.read_bytes(), stderr.read_bytes()

    def cargo(label, verb, *rest, status=0):
        return command(label, ["cargo", verb, "--locked", "--offline", "--quiet", *rest], status)

    def tests(label, suite, cases):
        stdout, _ = cargo(label, "test", "--test", suite, "--", "--test-threads=1", "--format", "pretty")
        expected_tests(stdout, cases)

    def parse(label, source, expected):
        stdout, stderr = cargo(label, "run", "--example", "parse", "--", source,
                               status=1 if expected is None else 0)
        expected_parse(source, stdout, stderr, expected)

    def cli_parse(label, source, *, before_alias=False):
        sample = out / f"{label}.txt"
        sample.write_bytes(source.encode("utf-8"))
        files[sample] = sample.read_bytes()
        stdout, _ = command(label, [str(binary), "parse", "src/grammar.rs", str(sample),
                                    "--output", "document-json"])
        expected_cli_document(source, stdout, before_alias=before_alias)

    for program in ("rustc", "cargo"):
        identity, _ = command(program, [program, "-vV"], cwd=out)
        require(identity.startswith(f"{program} {toolchain} ".encode()), f"unexpected {program}")
        receipt[program] = identity.decode()
    install = out / "install"
    binary = install / "bin" / ("adze.exe" if os.name == "nt" else "adze")
    if args.from_local_receipt:
        host = re.search(r"^host: (\S+)", receipt["rustc"], flags=re.MULTILINE)
        require(host, "missing native rustc host")
        image, link = retained_cli(args.from_local_receipt, args.candidate, tree, version, host[1])
        binary.parent.mkdir(parents=True)
        with binary.open("xb") as destination:
            destination.write(image)
        binary.chmod(0o700)
        require(fingerprint(binary) == hashlib.sha256(image).hexdigest(), "CLI copy changed")
        receipt["local_install"] = link
        output, _ = command("version", [str(binary), "--version"], cwd=out)
        require(output.strip() == f"adze {version}".encode(), "wrong installed adze version")
    else:
        env["CARGO_TARGET_DIR"] = str(out / "install-target")
        command("install-cli", ["cargo", "install", "--offline", "--debug", "--root", str(install),
                               "--version", "=" + version, "--bin", "adze", "adze-cli"], cwd=out)
    receipt["installed_cli"] = fingerprint(binary)
    env["CARGO_TARGET_DIR"] = str(target)
    command("init", [str(binary), "init", "calc", "--output", str(parent)], cwd=parent)
    files.update({file: file.read_bytes() for file in project.rglob("*") if file.is_file()})
    manifest = tomllib.loads(files[project / "Cargo.toml"].decode())
    require(manifest["dependencies"]["adze"] == {"version": version}
            and manifest["build-dependencies"]["adze-tool"] == {"version": version}
            and manifest["workspace"] == {}, "expected the version-only generated starter")
    readme = project / "README.md"
    readme.chmod(stat.S_IREAD)
    target.mkdir()
    sentinel = target / "same-target.txt"
    sentinel.write_bytes(b"keep the same target across builds\n")
    files[sentinel] = sentinel.read_bytes()
    command("lock", ["cargo", "generate-lockfile", "--offline"])
    lock = project / "Cargo.lock"
    files[lock] = lock.read_bytes()
    receipt["starter_lock"] = fingerprint(lock)
    if args.measure_starter:
        starter = {p.relative_to(project): data for p, data in files.items() if p.is_relative_to(project)}
    metadata, _ = cargo("dependencies", "metadata", "--format-version", "1")
    check_lock(project, json.loads(metadata), vendor, packages)
    if args.from_local_receipt:
        health, _ = command("doctor", [str(binary), "doctor", "--path", ".", "--format", "json"])
        report = json.loads(health)
        checks = report["checks"]
        require(report["schema"] == "adze.doctor.v1" and report["summary"] == "checks_passed"
                and report["exit_code"] == 0
                and {"project", "features", "dependencies", "toolchain"} <= {c["id"] for c in checks}
                and all(c["status"] == "passed" for c in checks), "unexpected doctor result")
    tests("generated", "parse", GENERATED)
    parse("precedence", "1 + 2 * 3", PRECEDENCE)
    parse("invalid", "1 + @", None)
    cli_parse("cli-precedence", "1 + 2 * 3")
    cli_parse("cli-invalid", "1 + @")
    test = project / "tests/consumer.rs"
    with test.open("xb") as stream:
        stream.write(FIXTURE.read_bytes())
    files[test] = test.read_bytes()
    tests("public-api", "consumer", CONSUMER)
    parse("baseline", "9 - 2", None)
    grammar = project / "src/grammar.rs"
    (out / "original.rs").write_bytes(files[grammar])
    extension, broken, repair = grammar_edits(files[grammar])
    for label, source in [("extend", extension), ("break", broken), ("repair", repair)]:
        grammar.write_bytes(source)
        files[grammar] = source
        (out / f"{label}.rs").write_bytes(source)
        stdout, stderr = cargo(label, "build", "--example", "parse", status=101 if label == "break" else 0)
        if label == "break":
            require(not stdout, "unexpected build output on failure")
            expected_break(stderr)
        elif label == "extend":
            parse("subtraction", "9 - 2", SUBTRACTION)
            parse("alias-before", "9 ~ 2", None)
            cli_parse("cli-alias-before", "9 ~ 2", before_alias=True)
        else:
            parse("alias-after", "9 ~ 2", SUBTRACTION)
            cli_parse("cli-alias-after", "9 ~ 2")
            parse("subtraction-after", "9 - 2", SUBTRACTION)
    tests("regression", "parse", GENERATED)
    tests("public-api-after", "consumer", CONSUMER)
    if args.with_config_dsl:
        check_fixture_source(args.candidate, inputs)
        fixture = snapshot / "scripts/fixtures/package-starter/config.py"
        config = {"commands": [], "driver": fingerprint(fixture),
                  "helper": fingerprint(fixture.with_name("config-edit.rs")),
                  "contract": fingerprint(snapshot / "samples/config-dsl/tests/support/edit_debug_contract.rs")}
        config["files"] = runpy.run_path(str(fixture))["exercise"](
            out, binary, version, partial(command, journal=config["commands"]), files,
            partial(check_lock, vendor=vendor, packages=packages))
        receipt["config_dsl"] = config
    if args.measure_starter:
        check_fixture_source(args.candidate, inputs)
        fixture = snapshot / "scripts/fixtures/package-starter/timing.py"
        timing = {"schema": "adze.starter-timing.v1", "runner_class": args.measure_starter,
                  "advisory": True, "driver": fingerprint(fixture)}
        timing.update(runpy.run_path(str(fixture))["exercise"](
            out, starter, extension, files, command, expected_parse, PRECEDENCE, SUBTRACTION))
        receipt["timing"] = timing
    require(not readme.stat().st_mode & stat.S_IWRITE, "read-only README changed")
    require(fingerprint(binary) == receipt["installed_cli"], "installed image changed")
    receipt["grammar"] = {phase: fingerprint(out / f"{phase}.rs")
                          for phase in ("original", "extend", "break", "repair")}
    if fixtures:
        check_fixture_source(args.candidate, inputs)
    (out / "rehearsal.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(f"Offline starter rehearsal passed. See {out / 'rehearsal.json'}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vendor", required=True, type=Path, help="versioned Cargo directory source")
    parser.add_argument("--candidate", required=True, help="full source commit of the packaged crates")
    parser.add_argument("--from-local-receipt", type=Path,
                        help="trusted directory from this local release run (executes its installed CLI)")
    parser.add_argument("--with-config-dsl", action="store_true",
                        help="also exercise the policy sample and its shared grammar edit contract")
    parser.add_argument("--measure-starter", metavar="RUNNER_CLASS",
                        help="also time cold, unchanged and edited builds and repeated parses (advisory)")
    parser.add_argument("--output", required=True, type=Path, help="new directory outside the repository")
    try:
        run(parser.parse_args())
    except (KeyError, OSError, TypeError, ValueError, subprocess.SubprocessError) as error:
        sys.exit(f"Starter rehearsal failed: {error}")
