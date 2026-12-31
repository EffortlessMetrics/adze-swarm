"""A real policy consumer and the shared grammar repair contract, entirely offline."""

import hashlib
import json
import os
from pathlib import Path
import re
import tomllib

FIXTURES = Path(__file__).resolve().parent
SAMPLE = FIXTURES.parents[2] / "samples/config-dsl"
PHASES = ("config-edit-baseline", "config-edit-extension", "config-edit-break", "config-edit-repair")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def check_typed(case, stdout, stderr):
    if case == "valid":
        expected = b"retries=3\ntargets=api,worker\ntimeout_seconds=30\n"
        require(stdout.replace(b"\r\n", b"\n") == expected and not stderr, "wrong policy values")
    else:
        diagnostic = (b"leaf conversion failed: number too large for `u16` (0 to 65535) at 1:11 (bytes 10..15)\n"
                      b"retries = 65536;\n          ^^^^^\n")
        require(case == "overflow" and not stdout and stderr.replace(b"\r\n", b"\n") == diagnostic,
                "expected only the u16 conversion diagnostic at bytes 10..15")


def check_document(source, stdout, known_fields=None):
    """Validate the selected Policy and real numeric leaves, including overflow."""
    doc = json.loads(stdout)
    root = doc["tree"]["root"]
    count = doc["metadata"]["error_count"]
    length = doc["source"]["byte_len"]
    require(doc["schema"] == "adze.document.v1" and doc["language"]["name"] == "retry_config"
            and doc["metadata"]["outcome"] == "complete" and type(count) is int and count == 0
            and doc["diagnostics"] == [] and type(length) is int and length == len(source),
            "expected a clean, complete policy document")
    number, name = "_/[0-9]+/", "_/[a-zA-Z_][a-zA-Z0-9_]*/"

    # Revision 5 projects each list element directly onto Policy. IDs are
    # local to a grammar, but a label and its ID must identify each other.
    by_label = dict(known_fields or {})
    by_id = {field_id: label for label, field_id in by_label.items()}
    expected_targets = ["api", "worker"] if b"worker" in source else ["api"]
    expected_fields = {
        "source_file": [None],
        "Policy": ["_retries", "_retries_equals", "retries", "_retries_end",
                   "_targets", "_targets_equals", "_targets_open", "targets",
                   *([None, "targets"] if len(expected_targets) == 2 else []),
                   "_targets_close", "_targets_end"],
        "Timeout": ["_timeout", "_equals", "seconds", "_end"],
    }
    if b"timeout" in source:
        expected_fields["Policy"].append("timeout")
    target_values = []

    def check_edge(parent, index, edge):
        actual = edge.get("child_index")
        require(type(actual) is int and actual == index, f"expected {parent} child index {index}")
        child = edge["node"]
        label, field_id = edge["field_name"], edge["field_id"]
        if label is not None or field_id is not None:
            require(isinstance(label, str) and label and type(field_id) is int and 1 <= field_id <= 65535
                    and by_label.setdefault(label, field_id) == field_id
                    and by_id.setdefault(field_id, label) == label, "inconsistent policy field")
        if child["kind"] == name or label == "targets":
            require(parent == "Policy" and label == "targets" and child["kind"] == name,
                    "expected a direct Policy.targets element")
            target_values.append(child["text"])
        if child["kind"] == "," or child["flags"]["extra"]:
            require(label is None, "expected unfielded policy separator or trivia")

    def matches_point(point, offset):
        prefix = source[:offset]
        return (isinstance(point, dict) and type(point.get("row")) is int
                and type(point.get("column")) is int and point == {
                    "row": prefix.count(b"\n"), "column": len(prefix.rsplit(b"\n", 1)[-1])})

    def visit(node, cursor):
        kind, flags, span = node["kind"], node["flags"], node["range"]
        start, end = span["start_byte"], span["end_byte"]
        require(type(start) is int and type(end) is int and start == cursor <= end <= length
                and matches_point(span["start_point"], start) and matches_point(span["end_point"], end),
                "unexpected byte range or point in policy document")
        require(kind == node["grammar_kind"] and all(flags[k] is False for k in
                ("error", "missing", "has_error")), "unexpected error or grammar symbol")
        children = node["children"]
        require(isinstance(children, list), "expected a list of policy children")
        if flags["terminal"] is True:
            token = source[start:end].decode()
            require(not children and token and node["text"] == token, "wrong policy token")
            if token.isspace() or token.startswith("#"):
                expected = r"_/[ \t\r\n]+/" if token.isspace() else r"_/#[^\r\n]*/"
                require(flags["extra"] is True and kind == expected, "wrong comment or whitespace")
                return [], end
            if re.fullmatch("[0-9]+", token):
                expected = number
            elif token in ("api", "worker"):
                expected = name
            else:
                expected = token
            require(flags["extra"] is False and kind == expected, "wrong terminal in policy")
            return [kind], end

        require(flags["terminal"] is False and flags["extra"] is False, "wrong policy node flags")
        content, labels = [], []
        for index, child in enumerate(children):
            check_edge(kind, index, child)
            parts, cursor = visit(child["node"], cursor)
            content.extend(parts)
            if parts:
                labels.append(child["field_name"])
            else:
                require(child["field_name"] is None, "unexpected field on an empty policy child")
        require(cursor == end, "children do not cover their parent")
        # Auxiliary sequence/repeat names contain implementation-specific IDs.
        if re.fullmatch(r"_(?:seq|repeat|choice)_aux_[0-9]+", kind):
            require(not content, "expected direct fields, not a nonempty policy wrapper")
            return content, end
        require(labels == expected_fields.get(kind), f"wrong {kind} field names or order: {labels}")
        return [(kind, content)], end

    shape, end = visit(root, 0)
    require(target_values == expected_targets, "wrong policy targets or order")
    targets = [name, ",", name] if len(expected_targets) == 2 else [name]
    fields = ["retries", "=", number, ";", "targets", "=", "[",
              *targets, "]", ";"]
    if b"timeout" in source:
        fields.append(("Timeout", ["timeout", "=", number, ";"]))
    require(shape == [("source_file", [("Policy", fields)])] and end == length,
            "expected the selected retry policy with all fields and numeric tokens")
    return by_label


def exercise(out, binary, version, command, files, check_lock):
    """Keep the existing command recorder, offline source, target and sentinels."""
    base = out / "config"
    sample = base / "sample"
    edit = base / "edit"
    snapshots = {}

    def remember(path):
        data = path.read_bytes()
        files[path] = data
        snapshots[path.relative_to(base).as_posix()] = hashlib.sha256(data).hexdigest()

    def save(path, data):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        files[path] = data
        snapshots[path.relative_to(base).as_posix()] = hashlib.sha256(data).hexdigest()

    def prepare(project, label):
        command(label + "-lock", ["cargo", "generate-lockfile", "--offline"], cwd=project)
        lock = project / "Cargo.lock"
        remember(lock)
        metadata, _ = command(label + "-metadata",
                              ["cargo", "metadata", "--locked", "--offline", "--format-version", "1"],
                              cwd=project)
        check_lock(project, json.loads(metadata))

    # Keep the actual application, including its CLI and diagnostics. Only
    # replace the two local Adze paths with exact package requirements.
    manifest = (SAMPLE / "Cargo.toml").read_text("utf-8")
    for path in ("../../runtime", "../../tool"):
        anchor = f'path = "{path}"'
        require(manifest.count(anchor) == 1, f"unexpected sample dependency: {path}")
        manifest = manifest.replace(anchor, f'version = "={version}"')
    parsed = tomllib.loads(manifest)
    require(parsed["dependencies"]["adze"] == {"version": "=" + version, "default-features": False}
            and parsed["build-dependencies"]["adze-tool"] == {"version": "=" + version},
            "expected the version-only policy sample")
    save(sample / "Cargo.toml", manifest.encode())
    for relative in ("src/lib.rs", "src/main.rs", "src/diagnostics.rs", "build.rs",
                     "fixtures/valid.policy", "fixtures/overflow.policy"):
        save(sample / relative, files[SAMPLE / relative])
    prepare(sample, "sample")
    known_fields = {}
    for case in ("valid", "overflow"):
        policy = f"fixtures/{case}.policy"
        stdout, stderr = command("config-" + case,
                                 ["cargo", "run", "--locked", "--offline", "--quiet", "--", policy],
                                 cwd=sample, status=1 if case == "overflow" else 0)
        check_typed(case, stdout, stderr)
        document, _ = command("config-document-" + case,
                              [str(binary), "parse", "src/lib.rs", policy, "--output", "document-json"],
                              cwd=sample)
        known_fields = check_document(files[sample / policy], document, known_fields)

    # The source test's package identity is part of its negative oracle.
    # Use a second small project so no source or expected error needs rewriting.
    save(edit / "Cargo.toml", f"""[package]
name = "edit-debug-probe"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]

[dependencies]
adze = {{ version = "={version}", default-features = false }}

[build-dependencies]
adze-tool = "={version}"

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
""".encode())
    save(edit / "src/lib.rs", files[sample / "src/lib.rs"])
    save(edit / "build.rs", files[sample / "build.rs"])
    save(edit / "preserve-me.txt", b"unrelated user file\n")
    prepare(edit, "edit")

    helper = out / ("config-fixture.exe" if os.name == "nt" else "config-fixture")
    command("config-fixture-build", ["rustc", "--edition=2024", str(FIXTURES / "config-edit.rs"),
                                     "-o", str(helper)], cwd=out)
    plan, _ = command("config-fixture-prepare", [str(helper), "prepare"], cwd=out)
    steps = [line.split("\t") for line in plan.decode().splitlines()]
    require(tuple(step[0] for step in steps) == PHASES, "wrong edit sequence")
    statuses = []
    for label, *args in steps:
        phase = base / "plan" / label
        for filename, dest in [("grammar.rs", "src/lib.rs"), ("oracle.rs", "tests/journey_contract.rs")]:
            source = phase / filename
            remember(source)
            save(edit / dest, files[source])
        require(args[:5] == ["test", "--color", "never", "--locked", "--offline"],
                "expected a locked offline grammar test")
        command(label, ["cargo", *args], status=101 if label == "config-edit-break" else 0, cwd=edit)
        statuses.append(str(json.loads((out / label / "command.json").read_bytes())["status"]))
    command("config-fixture-audit", [str(helper), "audit", *statuses], cwd=out)
    return snapshots
