"""Fast negative controls for the package configuration walkthrough."""

import copy
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest

fixture = Path(__file__).parent / "fixtures/package-starter"
proof = runpy.run_path(str(fixture / "config.py"))


class ConfigExampleTests(unittest.TestCase):
    def test_config_uses_committed_bytes_and_requires_a_clean_candidate(self):
        with tempfile.TemporaryDirectory() as folder:
            # The driver resolves its own location. A Windows temporary folder
            # can use a short 8.3 name, which would not match.
            repo = Path(folder).resolve() / "repo"
            script = repo / "scripts/check-installed-starter.py"
            script.parent.mkdir(parents=True)
            shutil.copyfile(Path(__file__).with_name(script.name), script)
            driver = runpy.run_path(str(script))

            def git(*args):
                return subprocess.check_output(["git", *args], cwd=repo, text=True).strip()

            git("init", "-q", "--template=")
            git("config", "core.autocrlf", "true")
            git("config", "core.safecrlf", "false")
            relative = Path("samples/config-dsl/fixtures/valid.policy")
            working = repo / relative
            working.parent.mkdir(parents=True)
            working.write_bytes(b"retries=3;\r\n")
            git("add", "-f", str(relative), "scripts/check-installed-starter.py")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=.git/hooks",
                "commit", "-qm", "config fixture")
            head = git("rev-parse", "HEAD")

            def check(candidate):
                driver["check_fixture_source"](candidate, driver["CONFIG_INPUTS"])

            check(head)
            with self.assertRaisesRegex(ValueError, "clean candidate"):
                check("0" * 40)
            files = {}
            snapshot = Path(folder, "snapshot")
            driver["snapshot_fixtures"](head, snapshot, files, driver["CONFIG_INPUTS"])
            self.assertEqual(b"retries=3;\r\n", files[working])
            self.assertEqual(b"retries=3;\n", files[snapshot / relative])
            working.write_bytes(b"retries=4;\r\n")
            with self.assertRaisesRegex(ValueError, "clean candidate"):
                check(head)
            self.assertEqual(b"retries=3;\n", (snapshot / relative).read_bytes())

    def test_syntax_requires_a_policy_with_the_actual_overflow_token(self):
        source = b"retries=65536;targets=[api, worker];\r\n"
        name = "_/[a-zA-Z_][a-zA-Z0-9_]*/"
        space = r"_/[ \t\r\n]+/"

        def point(offset):
            if offset == len(source):
                return {"row": 1, "column": 0}
            return {"row": 0, "column": offset}

        def node(kind, start, end, children=None, *, extra=False):
            return {"kind": kind, "grammar_kind": kind,
                    "text": source[start:end].decode() if children is None else None,
                    "range": {"start_byte": start, "end_byte": end,
                              "start_point": point(start), "end_point": point(end)},
                    "flags": {"terminal": children is None, "error": False, "missing": False,
                              "extra": extra, "has_error": False},
                    "children": [{"node": child, "child_index": i, "field_name": None, "field_id": None}
                                 for i, child in enumerate(children or [])]}

        policy = node("Policy", 0, len(source), [
            node("retries", 0, 7), node("=", 7, 8), node("_/[0-9]+/", 8, 13), node(";", 13, 14),
            node("targets", 14, 21), node("=", 21, 22), node("[", 22, 23), node(name, 23, 26),
            node(",", 26, 27), node(space, 27, 28, extra=True), node(name, 28, 34),
            node("]", 34, 35), node(";", 35, 36), node(space, 36, 38, extra=True)])
        labels = ["_retries", "_retries_equals", "retries", "_retries_end", "_targets",
                  "_targets_equals", "_targets_open", "targets", None, None, "targets",
                  "_targets_close", "_targets_end", None]
        ids = [4, 6, 14, 5, 7, 10, 11, 16, None, None, 16, 8, 9, None]
        for edge, label, field_id in zip(policy["children"], labels, ids, strict=True):
            edge.update(field_name=label, field_id=field_id)
        doc = {"schema": "adze.document.v1", "language": {"name": "retry_config"},
               "metadata": {"outcome": "complete", "error_count": 0},
               "source": {"byte_len": len(source)}, "diagnostics": [],
               "tree": {"root": node("source_file", 0, len(source), [policy])}}
        verify = proof["check_document"]
        encoded = json.dumps(doc).encode()
        previous = verify(source, encoded)
        self.assertEqual(verify(source, encoded, previous), previous)
        for changed in ({"targets": 17}, {"seconds": 16}):
            with self.subTest(changed=changed), self.assertRaisesRegex(ValueError, "inconsistent policy field"):
                verify(source, encoded, changed)
        # Field IDs are grammar-local. The entire positive u16 range is valid.
        boundary = copy.deepcopy(doc)
        for i in (7, 10):
            boundary["tree"]["root"]["children"][0]["node"]["children"][i]["field_id"] = 65535
        verify(source, json.dumps(boundary).encode())
        for mutation in ("no-policy", "range", "point", "extra", "kind", "text",
                         "grammar-kind", "diagnostic", "missing", "gap", "count",
                         "old-container", "field-owner", "missing-label", "wrong-label", "field-id",
                         "boolean-id", "delimiter", "extra-field", "same-id", "wrong-order",
                         "wide-id", "zero-id", "swapped-indices", "duplicate-index",
                         "missing-index", "boolean-index", "numeric-label", "unfielded-number",
                         "boolean-row", "boolean-column"):
            wrong = copy.deepcopy(doc)
            root = wrong["tree"]["root"]
            policy = root["children"][0]["node"]
            value = policy["children"][2]["node"]
            if mutation == "no-policy":
                root["children"] = policy["children"]
            elif mutation == "range":
                policy["range"]["end_byte"] = 0
            elif mutation == "point":
                value["range"]["start_point"]["column"] = 234
            elif mutation == "boolean-row":
                value["range"]["start_point"]["row"] = False
            elif mutation == "boolean-column":
                root["range"]["end_point"]["column"] = False
            elif mutation == "extra":
                value["flags"]["extra"] = True
            elif mutation == "kind":
                value["kind"] = value["grammar_kind"] = "_/[a-zA-Z_][a-zA-Z0-9_]*/"
            elif mutation == "text":
                value["text"] = "12345"
            elif mutation == "grammar-kind":
                root["grammar_kind"] = "Expr"
            elif mutation == "diagnostic":
                wrong["diagnostics"] = [{}]
            elif mutation == "missing":
                value["flags"]["missing"] = True
            elif mutation == "gap":
                del policy["children"][2]
            elif mutation == "count":
                wrong["metadata"]["error_count"] = False
            else:
                fields = policy["children"]
                if mutation in ("old-container", "field-owner"):
                    kind = "Policy_targets_vec_contents" if mutation == "old-container" else "_seq_aux_7"
                    carrier = node(kind, 23, 34, [])
                    carrier["children"] = fields[7:11]
                    fields[7:11] = [{"child_index": 7, "node": carrier, "field_name": None, "field_id": None}]
                    for group in (fields, carrier["children"]):
                        for index, edge in enumerate(group):
                            edge["child_index"] = index
                elif mutation == "duplicate-index":
                    fields[10]["child_index"] = 7
                elif mutation == "swapped-indices":
                    fields[7]["child_index"], fields[10]["child_index"] = 10, 7
                elif mutation == "boolean-index":
                    fields[1]["child_index"] = True
                elif mutation == "missing-index":
                    del root["children"][0]["child_index"]
                elif mutation == "numeric-label":
                    fields[2]["field_name"] = "seconds"
                elif mutation == "unfielded-number":
                    fields[2].update(field_name=None, field_id=None)
                elif mutation == "missing-label":
                    fields[7]["field_name"] = None
                elif mutation == "wrong-label":
                    fields[10]["field_name"] = "retries"
                elif mutation == "field-id":
                    fields[10]["field_id"] = 17
                elif mutation in ("boolean-id", "wide-id", "zero-id"):
                    for i in (7, 10):
                        fields[i]["field_id"] = {"boolean-id": True, "wide-id": 65536, "zero-id": 0}[mutation]
                elif mutation == "delimiter":
                    fields[8].update(field_name="targets", field_id=16)
                elif mutation == "extra-field":
                    fields[9].update(field_name="retries", field_id=14)
                elif mutation == "same-id":
                    fields[2].update(field_name="retries", field_id=16)
                else:
                    fields[7], fields[10] = fields[10], fields[7]
                    fields[7]["child_index"], fields[10]["child_index"] = 7, 10
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                verify(source, json.dumps(wrong).encode())
        verify(source, json.dumps(doc).encode())

    def test_typed_failure_is_one_exact_overflow_without_a_value(self):
        verify = proof["check_typed"]
        error = (b"leaf conversion failed: number too large for `u16` (0 to 65535) at 1:11 (bytes 10..15)\n"
                 b"retries = 65536;\n          ^^^^^\n")
        valid = b"retries=3\ntargets=api,worker\ntimeout_seconds=30\n"
        for eol in [b"\n", b"\r\n"]:
            verify("valid", valid.replace(b"\n", eol), b"")
            verify("overflow", b"", error.replace(b"\n", eol))
        for case, out, err in [("valid", b"", b""), ("valid", valid, error),
                               ("overflow", valid, error), ("overflow", b"", b""),
                               ("overflow", b"", error + b"error: unrelated\n"),
                               ("overflow", b"", error.replace(b"10..15", b"10..14"))]:
            with self.subTest(case=case, out=out, err=err), self.assertRaises(ValueError):
                verify(case, out, err)


if __name__ == "__main__":
    unittest.main()
