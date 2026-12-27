"""Exercise the pinned parser and compiler with concurrent source-tree fixtures."""
from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from build_spec_graph import EXE, libraries
import spec_graph as graph

ROOT = Path(__file__).resolve().parents[1]
SPEC = "ADZE-SPEC-0042"
REQ = f"{SPEC}#one"


def document():
    fence = "`" * 3
    return f"""# {SPEC}: Fixture

Status: accepted

{fence}toml cargo-allow-requirements
schema_version = "1.0"

[[requirement]]
id = "one"
generation = 1
status = "accepted"
statement = "All views must agree."
claim_class = "runtime_behavior"

[[requirement]]
id = "two"
generation = 1
status = "accepted"
statement = "IDs must be local."
claim_class = "runtime_behavior"
{fence}
"""


def pilot(issue, path):
    return f"""schema_version = "2.0"
id = "adze.slice.{issue}.pilot.v1"
generation = 1
source_issue = "issue:{issue}"
design_reference = "{REQ}"
change_class = "behavior_change"
claim_boundary = "Fixture only."
non_goals = ["No promotion."]
return_conditions = ["Revisit on contract changes."]
owned_seams = ["{path}"]
shared_seams = ["runtime/src/lib.rs"]
forbidden_seams = ["policy/release-graph.toml"]
[[requirement_delta]]
requirement_id = "{REQ}"
requirement_generation = 1
[implementation_claim]
status = "outstanding"
[evidence]
state = "outstanding"
[support_claim]
state = "unchanged"
"""


class PinnedGraph(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # The wrapper verifies the source pin and rebuilds the adapter from
        # this checkout. The remaining cases directly exercise that binary.
        result = subprocess.run(
            ["bash", "scripts/spec-system.sh", "explain", "ADZE-SPEC-0003"],
            cwd=ROOT, stdout=subprocess.PIPE, check=True,
        )
        cls.actual = json.loads(result.stdout)
        cls.revision = cls.actual["spec_graph"]["cargo_allow_revision"]

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.doc = self.root / f"docs/specs/{SPEC}-fixture.md"
        self.doc.parent.mkdir(parents=True)
        self.doc.write_text(document(), encoding="utf-8")
        ledger = self.root / graph.OUTPUT
        ledger.parent.mkdir(parents=True)
        ledger.write_text(
            f'[[artifact]]\nid="{SPEC}"\nkind="spec"\nstatus="accepted"\n'
            f'path="docs/specs/{SPEC}-fixture.md"\n', encoding="utf-8")
        folder = self.root / graph.SLICES
        folder.mkdir(parents=True)
        self.first = folder / "pilot-1.toml"
        self.second = folder / "pilot-2.toml"
        self.left = pilot(870, "runtime/tests/query.rs")
        self.right = pilot(875, "runtime/src/diagnostic.rs")
        self.first.write_text(self.left, encoding="utf-8")
        self.second.write_text(self.right, encoding="utf-8")

    def scan(self):
        return graph.inspect(self.root, ROOT / graph.ADAPTER, self.revision)

    def reject(self, code):
        report, worklist = self.scan()
        self.assertEqual("failed", report["status"])
        self.assertEqual(report["findings"], worklist["findings"])
        self.assertIn(code, [f["code"] for f in report["findings"]], report["findings"])
        kinds = {item["kind"] for item in worklist["work_items"]}
        if {f["code"] for f in report["findings"]} <= graph.ADVISORY:
            # An overlap leaves the requirements readable, so open work stays listed.
            self.assertLess({"repair"}, kinds)
        else:
            self.assertEqual({"repair"}, kinds)

    def test_actual_explanation_preserves_native_artifact_and_spec_requirements(self):
        self.assertEqual(["ADZE-SPEC-0003"], [a["id"] for a in self.actual["artifacts"]])
        requirements = self.actual["spec_graph"]["requirements"]
        self.assertIn("ADZE-SPEC-0003#canonical-parse-product", [r["id"] for r in requirements])

    def test_bootstrap_keeps_the_pinned_build_out_of_caller_directories(self):
        target = self.root / "shared target"
        build = self.root / "shared intermediates"
        name = "ADZE-SPEC-0003#canonical-parse-product"
        result = subprocess.run(
            ["bash", "scripts/spec-system.sh", "explain", name],
            cwd=ROOT, stdout=subprocess.PIPE, check=True,
            env={**os.environ, "CARGO_TARGET_DIR": str(target), "CARGO_BUILD_BUILD_DIR": str(build)},
        )
        view = json.loads(result.stdout)
        self.assertEqual([name], [r["id"] for r in view["requirements"]])
        self.assertEqual(self.revision, view["cargo_allow_revision"])
        self.assertFalse(target.exists())
        self.assertFalse(build.exists())

    def test_real_pilots_share_a_requirement_without_promoting_it(self):
        name = "ADZE-SPEC-0003#canonical-parse-product"
        report, work = graph.inspect(ROOT, ROOT / graph.ADAPTER, self.revision)
        self.assertLessEqual({f["code"] for f in report["findings"]}, graph.ADVISORY)
        pilots = {"adze.slice.870.query-captures.v1", "adze.slice.875.typed-diagnostics.v1"}
        view = graph.explain(report, name)
        self.assertEqual([name], [r["id"] for r in view["requirements"]])
        self.assertTrue(pilots <= {s["id"] for s in view["slices"]})
        for identity in pilots:
            [item] = graph.explain(report, identity)["slices"]
            self.assertEqual(identity, item["id"])
            self.assertTrue((ROOT / item["path"]).is_file())
            self.assertEqual("unchanged", item["support_claim"]["state"])
        [row] = [w for w in work["work_items"] if w.get("requirement_id") == name]
        self.assertEqual("implementation_outstanding", row["kind"])
        self.assertTrue(pilots <= set(row["slice_ids"]))

    def test_template_parses_and_requires_distinct_ownership(self):
        # Validate the published example with the real ledger, away from
        # its matching pilot. Copying it unchanged into the live tree would
        # duplicate a real owner.
        shutil.copytree(ROOT / "docs/specs", self.root / "docs/specs", dirs_exist_ok=True)
        shutil.copyfile(ROOT / graph.OUTPUT, self.root / graph.OUTPUT)
        self.doc.unlink()
        self.second.unlink()
        shutil.copyfile(ROOT / "docs/templates/implementation-slice.toml", self.first)
        report, _ = self.scan()
        self.assertFalse(report["findings"])
        self.assertEqual(1, report["summary"]["slices"])
        shutil.copyfile(self.first, self.second)
        self.reject("seam_overlap")

    def test_disjoint_owners_with_shared_path_and_unreferenced_requirement(self):
        # One pilot can forbid the other's owned surface.
        self.first.write_text(self.left.replace("policy/release-graph.toml", "runtime/src/diagnostic.rs"))
        report, worklist = self.scan()
        self.assertEqual("passed", report["status"], report["findings"])
        self.assertEqual(2, len(report["graph"]["slices"]))
        linked, free = worklist["work_items"]
        self.assertEqual(REQ, linked["requirement_id"])
        self.assertEqual("implementation_outstanding", linked["kind"])
        self.assertEqual("unreferenced_requirement", free["kind"])
        self.assertEqual([], free["slice_ids"])
        ids = ["adze.slice.870.pilot.v1", "adze.slice.875.pilot.v1"]
        self.assertEqual(ids, linked["slice_ids"])
        view = graph.explain(report, REQ)
        self.assertEqual(ids, [item["id"] for item in view["slices"]])
        self.assertEqual("All views must agree.", view["requirements"][0]["statement"])
        view = graph.explain(report, ids[0])
        self.assertEqual([REQ], [r["id"] for r in view["requirements"]])
        self.assertEqual([ids[0]], [s["id"] for s in view["slices"]])
        native = {"artifacts": [{"id": "ADZE-SPEC-0011"}], "links": []}
        self.assertEqual(native, graph.explain(report, "ADZE-SPEC-0011", native))
        with self.assertRaisesRegex(ValueError, "no spec graph"):
            graph.explain(report, f"{SPEC}#missing")

    def test_explain_reports_an_overlap_but_refuses_a_broken_graph(self):
        adapter = self.root / graph.ADAPTER
        adapter.parent.mkdir(parents=True)
        shutil.copy2(ROOT / graph.ADAPTER, adapter)

        def run(*args):
            return subprocess.run([sys.executable, "-B", ROOT / "scripts/spec_graph.py", self.revision, *args],
                                  cwd=self.root, capture_output=True, text=True)

        self.second.write_text(self.right.replace("runtime/src/diagnostic.rs", "runtime/tests/query.rs"))
        result = run("--explain", REQ)
        self.assertEqual(0, result.returncode, result.stderr)
        self.assertIn("seam_overlap", result.stderr)
        self.assertEqual(REQ, json.loads(result.stdout)["id"])
        self.assertEqual(1, run().returncode)
        self.second.write_text(self.right.replace(f'requirement_id = "{REQ}"', f'requirement_id = "{SPEC}#none"'))
        result = run("--explain", REQ)
        self.assertEqual(1, result.returncode)
        self.assertIn("unknown_requirement", result.stderr)
        self.assertEqual("", result.stdout)

    def test_one_slice_can_link_two_specs_and_input_identity_covers_text(self):
        other = "ADZE-SPEC-0043"
        path = self.doc.with_name(f"{other}-fixture.md")
        path.write_text(document().replace(SPEC, other))
        ledger = self.root / graph.OUTPUT
        current = ledger.read_text()
        ledger.write_text(current + current.replace(SPEC, other))
        self.second.write_text(self.right + f"""
[[requirement_delta]]
requirement_id = "{other}#one"
requirement_generation = 1
""")
        before, _ = self.scan()
        self.assertEqual("passed", before["status"], before["findings"])
        view = graph.explain(before, "adze.slice.875.pilot.v1")
        self.assertEqual([REQ, f"{other}#one"], [req["id"] for req in view["requirements"]])
        path.write_text(path.read_text().replace("All views", "Both views"))
        after, _ = self.scan()
        self.assertNotEqual(before["inputs_sha256"], after["inputs_sha256"])

    def test_rejects_misidentified_docs_and_wrong_adapter_pin(self):
        with self.assertRaisesRegex(ValueError, "different cargo-allow pin"):
            graph.inspect(self.root, ROOT / graph.ADAPTER, "wrong")
        for old, new in [(SPEC, "ADZE-SPEC-0043"), ("Status: accepted", "Status: proposed")]:
            with self.subTest(old=old):
                self.doc.write_text(document().replace(old, new))
                self.reject("invalid_source")
        self.doc.write_text(document())
        self.doc.with_name("unregistered.md").write_text(document())
        self.reject("invalid_source")

    def test_unreadable_or_nested_slice_sources_cannot_disappear(self):
        self.second.write_bytes(b"\xff")
        self.reject("invalid_source")
        self.second.write_text(self.right)
        nested = self.second.parent / "nested"
        nested.mkdir()
        (nested / "hidden.toml").write_text(self.left)
        self.reject("invalid_source")

    def test_duplicate_stale_unknown_and_unlinked_references(self):
        for old, new, code in [
            ("875", "870", "duplicate_id"),
            ("requirement_generation = 1", "requirement_generation = 2", "slice_requirement_generation_mismatch"),
            (REQ, f"{SPEC}#absent", "unknown_requirement"),
            (f'design_reference = "{REQ}"', f'design_reference = "{SPEC}#two"', "unlinked_design"),
            ("issue:875", "issue:123", "slice_identity"),
            ('["No promotion."]', "[]", "empty_scope"),
        ]:
            with self.subTest(code=code):
                self.second.write_text(self.right.replace(old, new), encoding="utf-8")
                self.reject(code)

    def test_malformed_inactive_and_mutable_requirements(self):
        text = document()
        for candidate in [text + text, text.replace('id = "one"', 'id = "two"'),
                          text.replace("generation = 1", "generation = 0"),
                          text.replace("generation = 1", 'generation = 1\nworker = "me"'),
                          text.replace('status = "accepted"', 'status = "implemented"')]:
            with self.subTest(candidate=candidate):
                self.doc.write_text(candidate, encoding="utf-8")
                self.reject("invalid_requirement_block")
        self.doc.write_text(text.replace('status = "accepted"', 'status = "deferred"'))
        self.reject("inactive_requirement")

    def test_wrong_slice_vocabulary_and_mutable_fields(self):
        for candidate in [
            self.right.replace("behavior_change", "runtime_behavior_change"),
            self.right.replace("2.0", "1.0"),
            'branch = "main"\n' + self.right,
            self.right.replace("[evidence]", '[evidence]\nci_status="passed"'),
            self.right.replace('generation = 1', 'generation = 0'),
        ]:
            with self.subTest(candidate=candidate):
                self.second.write_text(candidate, encoding="utf-8")
                self.reject("invalid_slice")

    def test_promotion_validator_and_unverified_receipts(self):
        implemented = self.right.replace('status = "outstanding"', 'status = "implemented"')
        self.second.write_text(implemented)
        self.reject("runtime_implementation_without_evidence_closure")
        current = implemented.replace('state = "outstanding"', 'state = "current"')
        self.second.write_text(current)
        self.reject("runtime_proof_without_receipt")
        receipt = current.replace('state = "current"', 'state = "current"\nreceipt = "invented"')
        self.second.write_text(receipt)
        self.reject("unsupported_claim")
        self.second.write_text(receipt.replace('state = "unchanged"', 'state = "promoted"\nclaim = "unsupported"'))
        self.reject("unsupported_claim")

    def test_overlaps_on_component_boundaries_and_disallowed_paths(self):
        for path in ["runtime/tests/query.rs", "runtime/tests", "runtime/tests/query.rs/sub",
                     "RUNTIME/Tests/Query.rs", "runtime/src/lib.rs", "policy"]:
            with self.subTest(path=path):
                self.second.write_text(pilot(875, path))
                self.reject("seam_overlap")
        for path in ["../runtime", "runtime/./x", "/abs", "C:/tmp", "runtime/src/*", "runtime//src"]:
            with self.subTest(path=path):
                self.second.write_text(pilot(875, path))
                self.reject("invalid_seam")
        for old, new in [("runtime/src/lib.rs", "runtime/tests"), ("policy/release-graph.toml", "runtime/src/lib.rs"),
                         ('"runtime/src/diagnostic.rs"', '"a", "a"')]:
            with self.subTest(old=old):
                self.second.write_text(self.right.replace(old, new))
                self.reject("seam_overlap")
        self.second.write_text(pilot(875, "runtime/tests/query.rs2"))
        self.assertEqual("passed", self.scan()[0]["status"])

    def test_command_replaces_prior_success_with_actionable_failure(self):
        adapter = self.root / graph.ADAPTER
        adapter.parent.mkdir(parents=True)
        shutil.copy2(ROOT / graph.ADAPTER, adapter)
        cmd = [sys.executable, ROOT / "scripts/spec_graph.py", self.revision]
        subprocess.run(cmd, cwd=self.root, check=True, capture_output=True)
        self.second.write_text(pilot(875, "runtime/tests"))
        process = subprocess.run(cmd, cwd=self.root, capture_output=True)
        self.assertEqual(1, process.returncode)
        for text in (b"pilot-1.toml", b"pilot-2.toml", b"runtime/tests/query.rs", b"seam_overlap"):
            self.assertIn(text, process.stderr)
        for filename in ("spec-graph.json", "spec-graph-worklist.json"):
            report = json.loads((adapter.parent / filename).read_bytes())
            self.assertEqual("failed", report["status"])
            self.assertEqual("seam_overlap", report["findings"][0]["code"])


class BuildSelection(unittest.TestCase):
    def test_selects_only_the_current_build_and_correct_serde_core(self):
        with tempfile.TemporaryDirectory() as location:
            tree = Path(location).resolve()
            (tree / "Cargo.lock").write_text('[[package]]\nname="serde_json"\nversion="1"\nsource="registry"')
            debug = tree / "target/debug"
            (debug / "deps").mkdir(parents=True)
            pkg = tree / "crates/allow-policy"
            policy = {"reason": "compiler-artifact", "manifest_path": str(pkg / "Cargo.toml"),
                      "target": {"name": "allow_policy", "kind": ["lib"], "src_path": str(pkg / "src/lib.rs")},
                      "filenames": [str(debug / "deps/liballow_policy-test.rlib")]}
            target = {"reason": "compiler-artifact", "package_id": "registry#serde_json@1",
                      "target": {"name": "serde_json", "kind": ["lib"]}, "features": ["default", "std"],
                      "filenames": [str(debug / "deps/libserde_json-test.rlib")]}
            host = dict(target, features=["default", "preserve_order", "std"])
            exe = {"reason": "compiler-artifact", "target": {"name": "cargo-allow", "kind": ["bin"]},
                   "manifest_path": str(tree / "crates/cargo-allow/Cargo.toml"),
                   "executable": str(debug / f"cargo-allow{EXE}")}
            done = {"reason": "build-finished", "success": True}
            for item in (policy, target):
                Path(item["filenames"][0]).touch()
            Path(exe["executable"]).touch()
            good = [policy, host, target, exe, done]
            self.assertEqual(Path(target["filenames"][0]), libraries(tree, map(json.dumps, good))["serde_json"])
            for bad in [good[:-1], good + [done], [policy, host, exe, done], [target] + good,
                        [dict(policy, manifest_path="wrong"), target, exe, done],
                        [dict(target, package_id="other"), policy, exe, done]]:
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    libraries(tree, map(json.dumps, bad))


if __name__ == "__main__":
    unittest.main()
