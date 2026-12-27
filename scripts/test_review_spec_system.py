"""Exercise the source comparison independently of the hosted job."""
from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import review_spec_system as review

ROOT = Path(__file__).resolve().parents[1]


class PolicyJob(unittest.TestCase):
    def test_advisory_runs_after_the_native_controls_and_uploads_its_own_directory(self):
        workflow = (ROOT / ".github/workflows/ci-policy.yml").read_text()
        steps = workflow.split("  source-of-truth:", 1)[1].split("  glr-invariants:", 1)[0]
        self.assertIn("check-doc-artifacts --mode blocking", steps)
        self.assertIn("check-spec-system --mode blocking", steps)
        # #920 retired the singleton check. No step may bring it back.
        self.assertNotIn("active-goal", workflow)
        self.assertNotIn("active_goal", workflow)
        self.assertIn("scripts/review_spec_system.py", steps)
        legacy, advisory = steps.split("id: spec_review", 1)
        self.assertNotIn("continue-on-error", legacy)
        self.assertIn("if: always()", advisory)
        self.assertIn("continue-on-error: true", advisory)
        self.assertIn("path: ${{ steps.spec_review.outputs.directory }}", advisory)
        self.assertNotIn("path: target/cargo-allow", advisory)


class ReceiptCollection(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.raw = self.root / review.spec_graph.REPORTS
        self.raw.mkdir(parents=True)
        self.out = self.root / "review"
        self.out.mkdir()
        wrapper = self.root / review.PINNED[1]
        wrapper.parent.mkdir()
        wrapper.write_text("revision=" + "a" * 40 + "\n")

    def test_bootstrap_failure_discards_old_outputs_but_retains_logs_and_work(self):
        for name in review.REPORTS:
            (self.raw / name).write_text("old result")
        (self.raw / "spec-graph-adapter").write_text("build output")

        def failed(root, command, path):
            if command == review.NATIVE:
                path.write_text("legacy failed")
                return 9
            path.write_text("source checkout missing")
            (self.raw / "doctor.txt").write_text("new partial output")
            return 2

        source = {"clean": True, "commit": "fixture", "tree": "fixture"}
        with patch.object(review, "identify", return_value=source), \
                patch.object(review, "run", side_effect=failed), redirect_stdout(io.StringIO()):
            self.assertEqual(review.collect(self.root, self.out), 1)
        result = json.loads((self.out / "review.json").read_text())
        self.assertEqual(result["exits"], {"native": 9, "pinned": 2})
        self.assertEqual(result["reports"], ["doctor.txt"])
        self.assertNotIn("inventory", result)
        self.assertEqual((self.out / "doctor.txt").read_text(), "new partial output")
        self.assertFalse((self.out / "spec-graph-adapter").exists())
        self.assertEqual((self.out / "native.log").read_text(), "legacy failed")
        self.assertIn("Missing fresh reports", (self.out / "review.md").read_text())
        work = json.loads((self.out / "review-worklist.json").read_text())
        self.assertEqual(work["work_items"], result["work_items"])
        self.assertTrue(work["work_items"])

    def test_nonempty_destination_is_never_reused(self):
        sentinel = self.out / "review.md"
        sentinel.write_text("keep")
        with self.assertRaisesRegex(ValueError, "empty output"):
            review.collect(self.root, self.out)
        self.assertEqual(sentinel.read_text(), "keep")


class RealInventory(unittest.TestCase):
    """Build the pin once. Change copies of its reports for negative cases."""

    @classmethod
    def setUpClass(cls):
        # Exit 1 also covers overlapping seams that main already has.
        status = subprocess.run(review.PINNED, cwd=ROOT).returncode
        if status not in (0, 1):
            raise RuntimeError(f"The pinned command exited with {status}")
        folder = ROOT / review.spec_graph.REPORTS
        cls.reports = {name: (folder / name).read_bytes() for name in review.REPORTS}
        script = (ROOT / review.PINNED[1]).read_text()
        cls.revision = re.search(r"^revision=([0-9a-f]{40})$", script, re.MULTILINE)[1]

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.out = Path(temporary.name)
        for name, content in self.reports.items():
            (self.out / name).write_bytes(content)

    def test_concurrent_slices_are_not_reduced_to_one_active_goal(self):
        info = review.comparison(ROOT, self.out, self.revision)
        self.assertIn("adze.slice.870.query-captures.v1", info["slice_ids"])
        self.assertIn("adze.slice.875.typed-diagnostics.v1", info["slice_ids"])
        self.assertEqual(info["native_artifacts"], info["audit"]["artifacts"] + len(info["omitted_goals"]))
        self.assertTrue(info["native_only_pairs"])
        self.assertEqual(info["graph"]["slices"], len(info["slice_ids"]))
        findings = json.loads(self.reports["spec-graph.json"])["findings"]
        self.assertLessEqual({item["code"] for item in findings}, review.spec_graph.ADVISORY)
        self.assertGreater(info["graph"]["work_items"], 0)

    def test_partial_audit_and_inconsistent_worklists_cannot_qualify(self):
        for name, field, value in (
            ("spec-system.json", "artifacts", []),
            ("spec-system-worklist.json", "links", []),
            ("spec-graph-worklist.json", "snapshot_id", "wrong"),
            ("spec-graph-worklist.json", "work_items", []),
            ("spec-graph.json", "inputs", {}),
            ("spec-graph.json", "slices", {}),
        ):
            with self.subTest(name=name, field=field):
                copy = json.loads(self.reports[name])
                copy[field] = value
                (self.out / name).write_text(json.dumps(copy))
                with self.assertRaises(ValueError):
                    review.comparison(ROOT, self.out, self.revision)
                (self.out / name).write_bytes(self.reports[name])

    def test_wrong_tool_and_foreign_source_are_reported(self):
        with self.assertRaisesRegex(ValueError, "different tool or source"):
            review.comparison(ROOT, self.out, "0" * 40)
        foreign = json.loads(self.reports["spec-system.json"])
        foreign["source_tree_root"] = str(self.out)
        (self.out / "spec-system.json").write_text(json.dumps(foreign))
        with self.assertRaisesRegex(ValueError, "another source tree"):
            review.comparison(ROOT, self.out, self.revision)

    def test_count_preserving_changes_do_not_override_the_pinned_graph(self):
        graph = json.loads(self.reports["spec-graph.json"])
        work = json.loads(self.reports["spec-graph-worklist.json"])
        graph["graph"]["diagnostics"] = [{"message": "stale graph"}]
        work["work_items"] = work["work_items"][:1] * len(work["work_items"])
        for name, data in (
            ("spec-graph.json", graph),
            ("spec-graph-worklist.json", work),
            ("spec-graph.json", dict(json.loads(self.reports["spec-graph.json"]), documents=[])),
        ):
            with self.subTest(name=name):
                (self.out / name).write_text(json.dumps(data))
                with self.assertRaises(ValueError):
                    review.comparison(ROOT, self.out, self.revision)
                (self.out / name).write_bytes(self.reports[name])

    def test_bad_json_shapes_and_unready_tool_keep_the_operator_receipt(self):
        doctor = self.reports["doctor.txt"]
        graph = json.loads(self.reports["spec-graph.json"])
        cases = (
            ("doctor.txt", doctor.replace(b"Ready: `true`", b"Ready: `false`")),
            ("doctor.txt", b"missing readiness\n"),
            ("spec-system.json", b"null"),
            ("spec-system-worklist.json", b"null"),
            ("spec-graph.json", json.dumps(dict(graph, slices=None)).encode()),
            ("spec-graph-worklist.json", b"null"),
        )
        with tempfile.TemporaryDirectory() as folder:
            raw = Path(folder)
            source = {"clean": True, "commit": "fixture", "tree": "fixture"}

            def replay(root, command, path):
                if command == review.NATIVE:
                    records = review.tomllib.loads((root / review.ledger.LEGACY).read_text())["artifact"]
                    path.write_text(f"doc-artifacts: {len(records)} artifacts registered\n"
                                    "doc-artifacts: all checks passed (0 warnings)\n")
                else:
                    path.write_text(f"cargo-allow source {self.revision}\ncargo-allow 0.2.0\n")
                    for name, data in outputs.items():
                        (raw / name).write_bytes(data)
                return 0

            for i, (name, data) in enumerate(((None, None), *cases)):
                with self.subTest(report=name, case=i):
                    outputs = self.reports.copy()
                    if name:
                        outputs[name] = data
                    out = self.out / str(i)
                    out.mkdir()
                    with patch.object(review.spec_graph, "REPORTS", raw), \
                            patch.object(review, "identify", return_value=source), \
                            patch.object(review, "run", side_effect=replay), redirect_stdout(io.StringIO()):
                        result = review.collect(ROOT, out)
                    repairs = json.loads((out / "review-worklist.json").read_text())["work_items"]
                    self.assertEqual(result, int(bool(repairs)))
                    if name is None:
                        # Overlaps on main are the only repair the real reports may hold.
                        known = ["Review the structural findings in spec-graph-worklist.json."] * bool(graph["findings"])
                        self.assertEqual(repairs, known)
                    self.assertEqual(repairs != known, bool(name))
                    self.assertTrue((out / "review.md").is_file())
                    if name:
                        self.assertEqual((out / name).read_bytes(), data)


if __name__ == "__main__":
    unittest.main()
