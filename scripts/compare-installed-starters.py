#!/usr/bin/env python3
"""Compare trusted local-release-receipt exports for one source (#880).

Only read files and local Git objects. Never execute an artifact. The producer
owns qualification. Check the two successful native jobs before using this.
"""

import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath, PureWindowsPath
import re
import runpy
import subprocess
import sys
import tomllib

SCRIPTS = Path(__file__).resolve().parent
CHECK = runpy.run_path(str(SCRIPTS / "check-installed-starter.py"))
CONFIG = runpy.run_path(str(SCRIPTS / "fixtures/package-starter/config.py"))
require = CHECK["require"]
evidence_file = CHECK["evidence_file"]
PARENT = CHECK["STARTER_PARENT"]
TARGETS = {"linux": "x86_64-unknown-linux-gnu", "win32": "x86_64-pc-windows-msvc"}
STARTER = """rustc cargo version init lock dependencies doctor generated precedence invalid
cli-precedence cli-invalid public-api baseline extend subtraction alias-before cli-alias-before
break repair alias-after cli-alias-after subtraction-after regression public-api-after""".split()
POLICY = """sample-lock sample-metadata config-valid config-document-valid config-overflow
config-document-overflow edit-lock edit-metadata config-fixture-build config-fixture-prepare
config-edit-baseline config-edit-extension config-edit-break config-edit-repair config-fixture-audit""".split()
TIMING = """timing-cold timing-cold-precedence timing-cold-subtraction timing-warm
timing-warm-precedence timing-warm-subtraction timing-edited timing-edited-precedence
timing-edited-subtraction timing-edited-alias timing-probe timing-repeat""".split()
FAILURES = {
    "invalid": 1, "baseline": 1, "alias-before": 1, "break": 101, "config-overflow": 1,
    "config-edit-break": 101, "timing-cold-subtraction": 1, "timing-warm-subtraction": 1,
    "timing-edited-alias": 1,
}
EDIT_TESTS = ("rejects_backoff", "parses_backoff", "parses_backoff", "parses_backoff_and_delay")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def canonical(data):
    return json.dumps(data, sort_keys=True, allow_nan=False, separators=(",", ":")).encode()


def decode(data):
    def unique(pairs):
        result = dict(pairs)
        require(len(result) == len(pairs), "duplicate JSON key")
        return result

    return json.loads(data, object_pairs_hook=unique)


def candidate(commit):
    require(re.fullmatch("[0-9a-f]{40}", commit), "supply the full candidate commit")

    def git(*args):
        return subprocess.check_output(["git", *args], cwd=SCRIPTS.parent)

    def blob(name):
        return git("cat-file", "blob", f"{commit}:{name}")

    def manifest(name):
        return tomllib.loads(blob(name).decode())

    def checkout_hashes(name):
        # These two inputs are read from the working copy. Windows Git may
        # materialize CRLF. The policy snapshot uses Git object bytes directly.
        data = blob(name)
        return {"git": digest(data), "crlf": digest(data.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"))}

    graph = manifest("policy/release-graph.toml")["ordered_crates"]
    require(graph and len(set(graph)) == len(graph), "invalid release graph")
    return {
        "candidate": commit, "tree": git("rev-parse", f"{commit}^{{tree}}").decode().strip(),
        "version": manifest("cli/Cargo.toml")["package"]["version"],
        "toolchain": manifest("rust-toolchain.toml")["toolchain"]["channel"],
        "crates": graph, "workspace_lock": checkout_hashes("Cargo.lock"),
        "driver": digest(blob("scripts/check-installed-starter.py")),
        "consumer_fixture": checkout_hashes("scripts/fixtures/package-starter/consumer.rs"),
        "config": {
            "driver": digest(blob("scripts/fixtures/package-starter/config.py")),
            "helper": digest(blob("scripts/fixtures/package-starter/config-edit.rs")),
            "contract": digest(blob("samples/config-dsl/tests/support/edit_debug_contract.rs")),
        },
        "policies": {case: digest(blob(f"samples/config-dsl/fixtures/{case}.policy"))
                     for case in ("valid", "overflow")},
    }


def commands(check, journal, labels):
    require([row["label"] for row in journal] == labels, "incomplete or reordered command list")
    outputs = {}
    for row in journal:
        label = row["label"]
        saved = decode(evidence_file(check, f"{label}/command.json").read_bytes())
        require(canonical(saved) == canonical(row), f"{label}: command differs from journal")
        require(type(row["status"]) is int and row["status"] == FAILURES.get(label, 0),
                f"{label}: unexpected exit")
        require(isinstance(row["argv"], list) and row["argv"]
                and all(isinstance(arg, str) and arg for arg in row["argv"])
                and isinstance(row["cwd"], str) and row["cwd"], f"{label}: invalid command")
        streams = []
        for stream in ("stdout", "stderr"):
            path = evidence_file(check, f"{label}/{stream}.bin")
            require(path.stat().st_size <= 16 * 1024 * 1024, f"{label}: oversized {stream}")
            data = path.read_bytes()
            require(digest(data) == row[stream], f"{label}: changed {stream}")
            streams.append(data)
        outputs[label] = tuple(streams)
    return outputs


# Reconstruct paths on the producing host, even when reading Windows on Linux.
def check_invocations(report):
    windows = report["platform"] == "win32"
    root = (PureWindowsPath if windows else PurePosixPath)(report["commands"][0]["cwd"])
    require(root.is_absolute(), "expected an absolute producer directory")
    starter = root / PARENT / "calc"
    sample, edit = root / "config/sample", root / "config/edit"
    binary = root / "install/bin" / ("adze.exe" if windows else "adze")
    helper = root / ("config-fixture.exe" if windows else "config-fixture")
    rows = {r["label"]: r for r in report["commands"] + report["config_dsl"]["commands"]}

    def expect(label, cwd, *args):
        row = rows.pop(label)
        require(row["cwd"] == str(cwd) and row["argv"] == list(map(str, args)),
                f"{label}: unexpected command or working directory")

    for program in ("rustc", "cargo"):
        expect(program, root, program, "-vV")
    expect("version", root, binary, "--version")
    expect("init", starter.parent, binary, "init", "calc", "--output", starter.parent)
    expect("doctor", starter, binary, "doctor", "--path", ".", "--format", "json")
    flags = ["--locked", "--offline", "--quiet"]
    for prefix, path in (("", starter), ("sample-", sample), ("edit-", edit)):
        expect(prefix + "lock", path, "cargo", "generate-lockfile", "--offline")
        expect(prefix + ("metadata" if prefix else "dependencies"), path, "cargo", "metadata",
               *(flags[:-1] if prefix else flags), "--format-version", "1")
    for label, suite in SUITES.items():
        expect(label, starter, "cargo", "test", *flags, "--test", suite,
               "--", "--test-threads=1", "--format", "pretty")
    for label, (source, _) in PARSES.items():
        expect(label, starter, "cargo", "run", *flags, "--example", "parse", "--", source)
    for label in ("extend", "break", "repair"):
        expect(label, starter, "cargo", "build", *flags, "--example", "parse")
    for label in DOCUMENTS:
        expect(label, starter, binary, "parse", "src/grammar.rs", root / f"{label}.txt",
               "--output", "document-json")
    for case in ("valid", "overflow"):
        policy = f"fixtures/{case}.policy"
        expect("config-" + case, sample, "cargo", "run", *flags, "--", policy)
        expect("config-document-" + case, sample, binary, "parse", "src/lib.rs", policy,
               "--output", "document-json")
    expect("config-fixture-build", root, "rustc", "--edition=2024",
           root / "config-source/scripts/fixtures/package-starter/config-edit.rs", "-o", helper)
    expect("config-fixture-prepare", root, helper, "prepare")
    for phase, test in zip(CONFIG["PHASES"], EDIT_TESTS, strict=True):
        expect(phase, edit, "cargo", "test", "--color", "never", "--locked", "--offline",
               "--test", "journey_contract", "--", "--exact", test, "--test-threads=1",
               "--format", "pretty", "--color", "never")
    expect("config-fixture-audit", root, helper, "audit", "0", "0", "101", "0")
    require(not rows, "unexpected commands")
    return root


SUITES = {"generated": "parse", "regression": "parse", "public-api": "consumer",
          "public-api-after": "consumer"}
PARSES = {
    "precedence": ("1 + 2 * 3", CHECK["PRECEDENCE"]), "invalid": ("1 + @", None),
    "baseline": ("9 - 2", None), "subtraction": ("9 - 2", CHECK["SUBTRACTION"]),
    "alias-before": ("9 ~ 2", None), "alias-after": ("9 ~ 2", CHECK["SUBTRACTION"]),
    "subtraction-after": ("9 - 2", CHECK["SUBTRACTION"]),
}
DOCUMENTS = ("cli-precedence", "cli-invalid", "cli-alias-before", "cli-alias-after")


def projection(raw):
    """Compare named fields, ordered syntax and diagnostic targets, independent of local IDs."""
    document = decode(raw)
    order, fields, by_id, kinds = {}, {}, {}, {}

    def visit(node):
        identity = node["id"]
        require(type(identity) is int and identity >= 0 and identity not in order,
                "invalid or duplicated document ID")
        order[identity] = len(order)
        # The repaired starter recognizes another spelling of subtraction.
        # Neither it nor the policy grammar declares symbol aliases.
        require(node["has_alias"] is False and node["alias_symbol_id"] is None,
                "unexpected symbol alias")
        for key in ("kind", "grammar_kind"):
            number = node["kind_id" if key == "kind" else "grammar_id"]
            require(type(number) is int and 0 <= number <= 65535 and isinstance(node[key], str)
                    and kinds.setdefault(number, node[key]) == node[key], "inconsistent symbol identity")
            node[key] = re.sub(r"^(_(?:seq|repeat|choice)_aux_)[0-9]+$", r"\1", node[key])
        require(node["kind_id"] == node["grammar_id"], "unaliased symbol IDs differ")
        for key in ("id", "kind_id", "grammar_id"):
            del node[key]
        for index, edge in enumerate(node["children"]):
            require(type(edge["child_index"]) is int and edge["child_index"] == index,
                    "wrong child position")
            label, field = edge["field_name"], edge.pop("field_id")
            if label is not None or field is not None:
                require(isinstance(label, str) and label and type(field) is int and 1 <= field <= 65535
                        and fields.setdefault(label, field) == field
                        and by_id.setdefault(field, label) == label, "inconsistent field identity")
            visit(edge["node"])

    visit(document["tree"]["root"])
    for problem in document["diagnostics"]:
        related = problem["related_nodes"]
        require(all(type(value) is int and value in order for value in related),
                "missing diagnostic target")
        problem["related_nodes"] = [order[value] for value in related]
    return digest(canonical(document))


def check_resolutions(check, root, version, packages, outputs):
    """Read captured Cargo paths as data. They do not exist on this machine."""
    def producer_path(raw):
        if isinstance(root, PureWindowsPath):
            raw = raw.removeprefix("\\\\?\\")
        path = type(root)(raw)
        require(path.is_absolute() and ".." not in path.parts, "invalid captured Cargo path")
        return path

    root = producer_path(str(root))
    vendor = root.parent / "packages/vendor"
    expected = {name: (vendor / f"{name}-{version}", sha) for name, sha in packages.items()}
    for label, project in (("dependencies", f"{PARENT}/calc"), ("sample-metadata", "config/sample"),
                           ("edit-metadata", "config/edit")):
        metadata = decode(outputs[label][0])
        lock = tomllib.loads(evidence_file(check, project + "/Cargo.lock").read_text("utf-8"))
        require(all(producer_path(metadata[k]) == root / "target"
                    for k in ("target_directory", "build_directory")), f"{label}: unexpected Cargo roots")
        CHECK["check_resolution"](root / project, metadata, vendor, expected, lock, producer_path)
        rows = metadata["packages"]
        nodes = metadata["resolve"]["nodes"]
        edges = {n["id"]: n["dependencies"] for n in nodes}
        require(len(rows) == len(nodes) == len(edges) and set(edges) == {r["id"] for r in rows},
                f"{label}: incomplete Cargo graph")
        pending, reached = [metadata["resolve"]["root"]], set()
        while pending:
            current = pending.pop()
            if current not in reached:
                require(current in edges and isinstance(edges[current], list), f"{label}: missing dependency")
                reached.add(current)
                pending.extend(edges[current])
        require(reached == set(edges), f"{label}: disconnected Cargo dependency")
        resolved = sorted((r["name"], r["version"], r["source"] or "") for r in rows)
        locked = sorted((r["name"], r["version"], r.get("source", "")) for r in lock["package"])
        require(resolved == locked and all(r["version"] == version for r in rows if r["name"] in packages),
                f"{label}: metadata and lock versions differ")


def parent_workspace(check, reported):
    outer = evidence_file(check, f"{PARENT}/Cargo.toml").read_bytes()
    require(outer == CHECK["PARENT_MANIFEST"] and digest(outer) == reported,
            "wrong parent workspace manifest")
    return reported


def check_grammar(check, hashes, stderr):
    """Bind the diagnostic to the authored bytes, including the on-disk line endings."""
    original = evidence_file(check, "original.rs").read_bytes()
    edits = ("extend", "break", "repair")
    stages = {"original": original, **dict(zip(edits, CHECK["grammar_edits"](original), strict=True))}
    require(hashes == {name: digest(data) for name, data in stages.items()},
            "starter edit hashes differ")
    for name in edits:
        data = evidence_file(check, name + ".rs").read_bytes()
        ending = b"\n" if name == "extend" else b"\r\n"
        stripped = data.replace(ending, b"")
        require(ending in data and b"\r" not in stripped and b"\n" not in stripped,
                f"{name}: wrong line endings")
        require(data == stages[name], f"{name}: wrong grammar")
    CHECK["expected_break"](stderr, stages["break"])


def check_starter(check, report, outputs):
    require(outputs["version"][0].strip() == f"adze {report['version']}".encode(), "wrong CLI version")
    doctor = decode(outputs["doctor"][0])
    require(doctor["schema"] == "adze.doctor.v1" and doctor["summary"] == "checks_passed"
            and type(doctor["exit_code"]) is int and doctor["exit_code"] == 0
            and {"project", "features", "dependencies", "toolchain"} <= {c["id"] for c in doctor["checks"]}
            and all(c["status"] == "passed" for c in doctor["checks"]), "failed doctor")
    for label, suite in SUITES.items():
        CHECK["expected_tests"](outputs[label][0], CHECK["GENERATED" if suite == "parse" else "CONSUMER"])
    for label, (source, expected) in PARSES.items():
        CHECK["expected_parse"](source, *outputs[label], expected)

    for label in ("extend", "break", "repair"):
        require(not outputs[label][0], f"{label}: unexpected build output")
    check_grammar(check, report["grammar"], outputs["break"][1])
    lock = evidence_file(check, f"{PARENT}/calc/Cargo.lock")
    require(CHECK["fingerprint"](lock) == report["starter_lock"], "starter lock differs")
    manifest = evidence_file(check, f"{PARENT}/calc/Cargo.toml").read_bytes()
    require(CHECK["starter_manifest"](manifest, report["version"]) == report["starter_manifest"],
            "starter manifest digest differs")
    CHECK["check_starter_metadata"](decode(outputs["dependencies"][0]), report["version"])

    documents = {}
    for label in DOCUMENTS:
        source = PARSES[label.removeprefix("cli-")][0]
        require(evidence_file(check, label + ".txt").read_bytes() == source.encode(), f"{label}: wrong input")
        data = outputs[label][0]
        CHECK["expected_cli_document"](source, data, before_alias=label == "cli-alias-before")
        documents[label] = projection(data)
    return documents


POLICY_CAUSE = (
    "grammar `retry_config`, `Policy`, field `backoff`: type `MissingBackoffType1138` is not declared "
    "as a struct or enum in this grammar module. Use the exact name of a grammar struct or enum, "
    "or set `text` or `pattern` in a single `#[adze::leaf(...)]` to read this field from a token"
)


def expected_policy_failure(lines, errors):
    """Recheck the two allowed signatures from tests/support/edit_debug_contract.rs."""
    if len(errors) == 1 and re.fullmatch(
        r"error: failed to run custom build command for `edit-debug-probe v0\.0\.0 \(.+\)`", errors[0]
    ):
        block = lines[lines.index(errors[0]) + 1:]
        if (len(block) < 6 or block[:2] != ["", "Caused by:"] or block[3] != "  --- stdout"
                or not re.fullmatch(r"  process didn't exit successfully: `(?:.*[/\\])?build-script-build"
                                    r"(?:\.exe)?` \(exit (?:status|code): 101\)", block[2])
                or block.count("  --- stderr") != 1):
            return False
        marker = block.index("  --- stderr")
        return marker >= 4 and marker + 1 < len(block) and bool(re.fullmatch(
            r"  Failed to build pure-Rust parser: src[/\\]lib\.rs:[1-9][0-9]*:[1-9][0-9]*: "
            + re.escape(POLICY_CAUSE), block[marker + 1]))

    if errors != [
        "error[E0412]: cannot find type `MissingBackoffType1138` in this scope",
        "error: could not compile `edit-debug-probe` (lib) due to 1 previous error",
    ]:
        return False
    details = iter(lines[lines.index(errors[0]) + 1:lines.index(errors[1])])
    for line in details:
        found = re.fullmatch(r"\s*--> src[/\\]lib\.rs:([1-9][0-9]*):[1-9][0-9]*", line)
        if found:
            declaration = "pub backoff: Option<MissingBackoffType1138>,"
            return any(row.strip() == found[1] and code.strip() == declaration
                       for row, _, code in (text.partition("|") for text in details))
    return False


def check_edit(phase, name, stdout, stderr):
    lines = stderr.decode().splitlines()
    require(not any(re.match(r"(?:test |running [0-9]+ tests?$)", line.strip()) for line in lines),
            f"{phase}: unexpected test output on stderr")
    errors = [line for line in lines if line.startswith(("error:", "error["))]
    if phase == "config-edit-break":
        require(not stdout and expected_policy_failure(lines, errors), "expected MissingBackoffType1138")
    else:
        require(not errors, f"{phase}: unexpected build failure")
        CHECK["expected_tests"](stdout, [name])
        require(re.search(rb"finished in [0-9]+\.[0-9]{2}s$", stdout.rstrip()), f"{phase}: incomplete run")


def check_policy(check, source, config, outputs):
    files = config["files"]
    required = {"sample/" + f for f in (
        "Cargo.toml", "Cargo.lock", "build.rs", "src/lib.rs", "src/main.rs", "src/diagnostics.rs",
        "fixtures/valid.policy", "fixtures/overflow.policy")}
    required.update("edit/" + f for f in (
        "Cargo.toml", "Cargo.lock", "build.rs", "src/lib.rs", "tests/journey_contract.rs", "preserve-me.txt"))
    required.update(f"plan/{phase}/{name}.rs" for phase in CONFIG["PHASES"] for name in ("grammar", "oracle"))
    require(set(files) == required, "incomplete policy snapshot")
    for name in sorted(required):
        path = evidence_file(check, f"config/{name}")
        require(CHECK["fingerprint"](path) == files[name], f"policy snapshot differs at {name}")
    require(files["edit/src/lib.rs"] == files["plan/config-edit-repair/grammar.rs"]
            and files["edit/tests/journey_contract.rs"] == files["plan/config-edit-repair/oracle.rs"]
            and len({files[f"plan/{phase}/grammar.rs"] for phase in CONFIG["PHASES"]}) == 4
            and files["edit/preserve-me.txt"] == digest(b"unrelated user file\n"),
            "missing edit, final repair or sentinel")

    fields, documents = {}, {}
    for case, expected in source["policies"].items():
        policy = evidence_file(check, f"config/sample/fixtures/{case}.policy").read_bytes()
        require(digest(policy) == expected, f"wrong {case} policy")
        CONFIG["check_typed"](case, *outputs[f"config-{case}"])
        label = f"config-document-{case}"
        raw = outputs[label][0]
        fields = CONFIG["check_document"](policy, raw, fields)
        documents[label] = projection(raw)

    plan = outputs["config-fixture-prepare"][0].decode().splitlines()
    rows = {r["label"]: r["argv"][1:] for r in config["commands"]}
    phases = CONFIG["PHASES"]
    require([line.split("\t") for line in plan] == [[p, *rows[p]] for p in phases], "wrong edit plan")
    for phase, name in zip(phases, EDIT_TESTS, strict=True):
        check_edit(phase, name, *outputs[phase])
    require(outputs["config-fixture-audit"][0].decode().splitlines() == [f"{p} verified" for p in phases],
            "incomplete edit verification")
    return documents


def tools(report, source, outputs, native):
    versions = {}
    for key in ("rustc", "cargo"):
        text = outputs[key][0].decode()
        lines = text.splitlines()
        host = f"host: {TARGETS[report['platform']]}"
        require(report[key] == text and lines[0].startswith(f"{key} {source['toolchain']} ")
                and [line for line in lines if line.startswith("host:")] == [host],
                f"wrong {key} toolchain")
        hashes = [line for line in lines if line.startswith("commit-hash:")]
        require(len(hashes) == 1 and re.fullmatch("commit-hash: [a-f0-9]{40}", hashes[0]),
                f"missing {key} revision")
        versions[key] = [lines[0], hashes[0]]
    require(versions["rustc"][0] == native["rust_version"], "registry and starter rustc differ")
    return versions


def registry_records(base, source, native):
    inventory = decode(evidence_file(base, "archive-provenance.json").read_bytes())
    require(inventory["kind"] == "local-release-archive-preparation"
            and inventory["schema_version"] == native["schema_version"] == "3"
            and native["kind"] == "local-registry-package-first"
            and native["archive_provenance"] == "archive-provenance.json", "unexpected registry schema")
    commands = native["commands"]
    expected = (("starter-cargo-test", 0), ("starter-parse-valid", 0), ("starter-parse-invalid", 1))
    for row, (name, status) in zip(commands, expected, strict=True):
        require(row["name"] == name and type(row["exit_code"]) is int and row["exit_code"] == status
                and row["success"] is (status == 0), f"wrong native result for {name}")
    require(commands[1]["stdout_excerpt"] == CHECK["PRECEDENCE"].decode().strip()
            and not commands[2].get("stdout_excerpt"), "wrong native starter value")
    CHECK["expected_parse"]("1 + @", b"", commands[2]["stderr_excerpt"].encode() + b"\n", None)

    records = {}
    for position, (name, row, package) in enumerate(zip(
            source["crates"], inventory["archives"], native["crates"], strict=True), 1):
        version = source["version"]
        require(row["name"] == name and row["state"] == "indexed_from_served_manifest"
                and type(row["cargo_metadata_exit_code"]) is int and row["cargo_metadata_exit_code"] == 0
                and type(package["publish_order"]) is int and package["publish_order"] == position,
                f"{name}: incomplete archive preparation")
        served = f"registry/crates/{name}/{version}/download"
        index = f"registry/index/{name[:2]}/{name[2:4]}/{name}"
        for key, path in (("served", served), ("sparse_index", index)):
            data = evidence_file(base, path).read_bytes()
            require(row[key] == {"path": path, "sha256": digest(data), "bytes": len(data)},
                    f"{name}: changed {key}")
        entry = decode(evidence_file(base, index).read_bytes())
        require((entry["name"], entry["vers"], entry["cksum"]) == (name, version, row["served"]["sha256"]),
                f"{name}: index references another package")
        records[name] = {k: row[k]["sha256"] for k in ("served", "sparse_index")}
    return records


def native_evidence(platform, registry, source):
    commit, tree, version = (source[k] for k in ("candidate", "tree", "version"))
    args = (commit, tree, version, TARGETS[platform])
    if platform == "linux":
        base = registry
        image, link = CHECK["retained_journey"](base, *args)
    else:
        image, link = CHECK["retained_cli"](registry, *args)
        base = registry / "adze-release-evidence"
    for name in ("qualification.json", "install/verified-build.json",
                 "install-lock/verified.json"):
        decode(evidence_file(base, name).read_bytes())
    native = decode(evidence_file(base, "journey-observations.json").read_bytes())
    require(native["qualification"]["release_graph_authority"] == native["authority"]
            == "policy/release-graph.toml", "wrong release graph")
    archives = CHECK["original_archives"](base, commit, tree, version, source["crates"])
    records = registry_records(base, source, native)
    return native, link, digest(image), {k: v[1]["package"] for k, v in archives.items()}, records


def read_host(platform, registry, starter, source):
    native, link, image, packages, records = native_evidence(platform, registry, source)
    prepared = evidence_file(starter, "packages/preparation.json").read_bytes()
    preparation = decode(prepared)
    path = evidence_file(starter, "check/rehearsal.json")
    check, raw = path.parent, path.read_bytes()
    report = decode(raw)
    require(report["platform"] == platform and report["local_install"] == link
            and report["installed_cli"] == image, "wrong host, registry linkage or installed CLI")
    require(report["package_first_qualified"] is False and preparation["package_first_qualified"] is False,
            "the starter cannot issue its own qualification")
    require(report["packages"] == preparation["packages"] == packages, "different original packages")
    for obj, key in ((preparation, "workspace_lock"), (report, "consumer_fixture")):
        choices = source[key]
        require(obj[key] == choices["git"] or (platform == "win32" and obj[key] == choices["crlf"]),
                f"unexpected checkout bytes for {key}")
    require(all(preparation[key] == source[key] for key in ("candidate", "tree")),
            "wrong preparation source")
    require(all(report[key] == source[key] for key in ("candidate", "version", "driver")),
            "wrong starter source")
    policy = report["config_dsl"]
    require(all(policy[key] == value for key, value in source["config"].items()), "wrong policy fixture")
    outputs = commands(check, report["commands"], STARTER)
    outputs.update(commands(check, policy["commands"], POLICY))
    root = check_invocations(report)
    parent = parent_workspace(check, report["parent_workspace"])
    check_resolutions(check, root, source["version"], packages, outputs)
    versions = tools(report, source, outputs, native)
    documents = check_starter(check, report, outputs)
    documents.update(check_policy(check, source, policy, outputs))
    timing = report.get("timing")
    if timing is not None:
        require(timing["schema"] == "adze.starter-timing.v1" and timing["advisory"] is True,
                "expected advisory measurements")
        commands(check, timing["commands"], TIMING)
    return {
        "platform": platform, "native": link, "installed_cli": image, "tools": versions,
        "parent_workspace": parent, "starter_manifest": report["starter_manifest"],
        "registry": records, "workspace_lock": preparation["workspace_lock"],
        "consumer_fixture": report["consumer_fixture"],
        "preparation_sha256": digest(prepared), "rehearsal_sha256": digest(raw),
        "commands": len(outputs), "advisory_commands": len(TIMING) if timing is not None else 0,
        "packages": packages, "grammar": report["grammar"], "documents": documents,
        "policy_sources": {k: v for k, v in policy["files"].items() if not k.endswith("Cargo.lock")},
    }


def compare(source, linux, windows):
    require((linux["platform"], windows["platform"]) == ("linux", "win32"), "expected both native hosts")
    for key in ("packages", "tools", "parent_workspace", "starter_manifest", "grammar",
                "policy_sources", "documents"):
        require(canonical(linux[key]) == canonical(windows[key]), f"platforms disagree on {key}")
    return {
        "schema": "adze.installed-comparison.v1", "source": source,
        "comparison": "matched", "hosts": [linux, windows],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", required=True)
    for host in ("linux", "windows"):
        parser.add_argument("--" + host, type=Path, nargs=2, metavar=("REGISTRY", "STARTER"), required=True)
    args = parser.parse_args()
    try:
        source = candidate(args.candidate)
        observations = []
        for platform, paths in zip(TARGETS, (args.linux, args.windows), strict=True):
            try:
                observations.append(read_host(platform, *paths, source))
            except (ValueError, OSError, IndexError, TypeError, KeyError, AttributeError) as error:
                raise ValueError(f"{platform} evidence: {error}") from error
        print(json.dumps(compare(source, *observations), indent=2, allow_nan=False))
    except (ValueError, OSError, KeyError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
