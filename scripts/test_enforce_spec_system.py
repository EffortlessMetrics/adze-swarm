"""Check which comparison results can fail the Source of Truth job."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import enforce_spec_system as enforce

ROOT = Path(__file__).resolve().parents[1]
HEAD = "a" * 40
PIN = "b" * 40


class Enforcement(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.out = Path(temporary.name)
        self.review = {"source": {"commit": HEAD, "clean": True}, "revision": PIN,
                       "exits": {"native": 0, "pinned": 0}, "inventory": {"native_artifacts": 1}}
        self.pinned, self.graph = [], []

    def classify(self):
        reports = {
            "review.json": self.review,
            "spec-system.json": {"findings": self.pinned, "summary": {"findings": len(self.pinned)},
                                 "artifacts": [{}]},
            "spec-graph.json": {"cargo_allow_revision": PIN, "findings": self.graph,
                                "summary": {"findings": len(self.graph), "requirements": 1, "slices": 1}},
        }
        for name, data in reports.items():
            (self.out / name).write_text(json.dumps(data))
        return enforce.classify(self.out, HEAD)

    def test_clean_comparison_passes(self):
        self.assertEqual(self.classify(), ([], []))

    def test_every_enforced_code_blocks_with_its_repair(self):
        self.assertEqual({layer: len(codes) for layer, codes in enforce.RULES.items()}, {"pinned": 7, "graph": 4})
        for layer, codes in enforce.RULES.items():
            for code in codes:
                with self.subTest(code=code):
                    self.pinned, self.graph = [], []
                    if layer == "pinned":
                        self.pinned = [{"kind": "k", "message": "m", "blocking_eligible": True, "blocking_reason": code}]
                    else:
                        self.graph = [{"code": code, "subject": "s", "message": "m"}]
                        self.review["exits"]["pinned"] = 1
                    blocking, advisory = self.classify()
                    self.assertEqual(len(blocking), 1)
                    self.assertTrue(blocking[0].startswith(code + ":"))
                    self.assertIn(enforce.REPAIRS[code], blocking[0])
                    self.assertEqual(advisory, [])

    def test_judgments_and_unrehearsed_codes_stay_advisory(self):
        self.pinned = [
            {"kind": "lifecycle", "message": "review is due", "blocking_eligible": False},
            {"kind": "k", "message": "m", "blocking_eligible": True, "blocking_reason": "federation_config_invalid"},
        ]
        self.graph = [{"code": code, "subject": "s", "message": "m"} for code in ("empty_scope", "seam_overlap")]
        self.review["exits"]["pinned"] = 1
        blocking, advisory = self.classify()
        self.assertEqual(blocking, [])
        self.assertEqual(len(advisory), 4)

    def test_every_advisory_exception_is_a_rehearsed_code(self):
        self.assertLessEqual(enforce.ADVISORY, set(enforce.REPAIRS))

    def test_skipped_declarations_block(self):
        for code in enforce.PARTIAL:
            with self.subTest(code=code):
                self.graph = [{"code": code, "subject": "s", "message": "m"}]
                self.assertEqual(len(self.classify()[0]), 1)

    def test_partial_stale_or_foreign_comparisons_never_pass(self):
        for change in (
            lambda: self.review["source"].update(commit="c" * 40),
            lambda: self.review["source"].update(clean=False),
            lambda: self.review.update(source=None),
            lambda: self.review.update(revision="d" * 40),
            lambda: self.review["exits"].update(pinned=1),
            lambda: self.review["exits"].update(pinned=None),
            lambda: self.review.pop("inventory"),
        ):
            with self.subTest():
                self.review = {"source": {"commit": HEAD, "clean": True}, "revision": PIN,
                               "exits": {"native": 0, "pinned": 0}, "inventory": {"native_artifacts": 1}}
                change()
                with self.assertRaises(ValueError):
                    self.classify()

    def test_an_advisory_finding_does_not_hide_a_partial_scan(self):
        self.graph = [{"code": "seam_overlap", "subject": "s", "message": "m"}]
        self.review["exits"]["pinned"] = 1
        self.assertEqual(self.classify()[0], [])
        del self.review["inventory"]
        with self.assertRaisesRegex(ValueError, "did not confirm full coverage"):
            self.classify()

    def test_missing_reports_fail_the_command(self):
        result = subprocess.run([sys.executable, "-B", "scripts/enforce_spec_system.py", self.out],
                                cwd=ROOT, capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("blocking incomplete comparison: review.json is missing", result.stderr)


class PolicyJob(unittest.TestCase):
    def test_the_job_enforces_after_uploading_and_without_an_escape(self):
        workflow = (ROOT / ".github/workflows/ci-policy.yml").read_text()
        job = workflow.split("  source-of-truth:", 1)[1].split("  glr-invariants:", 1)[0]
        before, step = job.split("- name: Enforce rehearsed structural rules", 1)
        self.assertIn("name: spec-system-review", before)
        step = step.split("\n      - ", 1)[0].split("\n\n", 1)[0]
        self.assertIn("scripts/enforce_spec_system.py", step)
        self.assertIn("if: always()", step)
        self.assertNotIn("continue-on-error", step)


if __name__ == "__main__":
    unittest.main()
