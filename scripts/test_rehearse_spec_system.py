"""Check the rule rehearsal offline. No pinned tool or network is needed."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import subprocess
import tempfile
import unittest

import rehearse_spec_system as rehearsal

ROOT = Path(__file__).resolve().parents[1]

# The blocking candidates listed in issue #919.
RULES = {
    "invalid profile or ledger syntax",
    "duplicate artifact IDs",
    "registered path missing",
    "invalid artifact kind or status",
    "unknown linked artifact ID",
    "artifact file missing its declared identity",
    "invalid requirement or slice schema",
    "unknown requirement references",
    "incompatible implementation, evidence or support claim transitions",
    "conflicting owned seams",
}


class PolicyJob(unittest.TestCase):
    def test_rehearsal_is_advisory_and_uploads_only_its_own_directory(self):
        workflow = (ROOT / ".github/workflows/ci-policy.yml").read_text()
        job = workflow.split("  source-of-truth:", 1)[1].split("  glr-invariants:", 1)[0]
        native, rehearsed = job.split("id: spec_rehearsal", 1)
        self.assertIn("check-doc-artifacts --mode blocking", native)
        step = rehearsed.split("- name: Upload rule rehearsal", 1)
        self.assertIn("continue-on-error: true", step[0])
        self.assertIn("scripts/rehearse_spec_system.py --out", step[0])
        self.assertIn("path: ${{ steps.spec_rehearsal.outputs.directory }}", step[1])
        self.assertIn("if-no-files-found: error", step[1])
        # Rehearsing must not switch the checked-in profile to enforcement.
        self.assertNotIn("spec-system.toml", job)


class Inventory(unittest.TestCase):
    def test_every_candidate_rule_has_a_named_fault_and_repair(self):
        self.assertEqual(RULES, {case[2] for case in rehearsal.CASES})
        names = [case[0] for case in rehearsal.CASES]
        self.assertEqual(len(names), len(set(names)))
        for name, layer, _, fault, expected, repair in rehearsal.CASES:
            with self.subTest(case=name):
                self.assertIn(layer, ("pinned", "graph"))
                self.assertTrue(callable(fault))
                self.assertTrue(expected)
                self.assertTrue(repair.strip().endswith("."))

    def test_lifecycle_and_freshness_judgments_are_not_rehearsed_for_blocking(self):
        text = " ".join(case[2] for case in rehearsal.CASES)
        for advisory in ("freshness", "closeout", "coverage", "proof"):
            self.assertNotIn(advisory, text)


class Scratch(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.folder = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.folder.cleanup)
        cls.tree = rehearsal.scratch(ROOT, Path(cls.folder.name))

    def changed(self):
        out = subprocess.check_output(["git", "status", "--porcelain"], cwd=self.tree, text=True)
        return [line[3:] for line in out.splitlines()]

    def test_scratch_is_a_separate_repository_in_blocking_mode(self):
        top = subprocess.check_output(["git", "rev-parse", "--show-toplevel"], cwd=self.tree, text=True).strip()
        self.assertEqual(Path(top).resolve(), self.tree)
        self.assertNotEqual(self.tree, ROOT)
        self.assertIn('mode = "blocking"', (self.tree / rehearsal.PROFILE).read_text())
        # The checked-in profile is not promoted by rehearsing.
        self.assertIn('mode = "advisory"', (ROOT / rehearsal.PROFILE).read_text())
        self.assertEqual([], self.changed())

    def test_each_fault_changes_one_tracked_file_and_restores(self):
        for name, _, _, fault, _, _ in rehearsal.CASES:
            with self.subTest(case=name):
                fault(self.tree)
                self.assertEqual(1, len(self.changed()), self.changed())
                rehearsal.restore(self.tree)
                self.assertEqual([], self.changed())

    def test_status_fault_leaves_the_ledger_header_alone(self):
        before = (self.tree / rehearsal.DERIVED).read_text().partition("[[artifact]]")[0]
        rehearsal.first_artifact("status", "implemented")(self.tree)
        self.addCleanup(rehearsal.restore, self.tree)
        header, _, records = (self.tree / rehearsal.DERIVED).read_text().partition("[[artifact]]")
        self.assertEqual(before, header)
        self.assertIn('status = "implemented"', records)

    def test_moved_anchor_stops_instead_of_rehearsing_nothing(self):
        with self.assertRaisesRegex(ValueError, "anchor"):
            rehearsal.edit(rehearsal.PROFILE, "no such text", "x")(self.tree)
        self.assertEqual([], self.changed())

    def test_restore_removes_untracked_and_ignored_leftovers(self):
        (self.tree / "target").mkdir(exist_ok=True)
        (self.tree / "target/leftover.json").write_text("{}")
        (self.tree / "stray.toml").write_text("")
        rehearsal.restore(self.tree)
        self.assertFalse((self.tree / "target").exists())
        self.assertFalse((self.tree / "stray.toml").exists())


class Verdicts(unittest.TestCase):
    """Drive the loop with scripted checks so every verdict path is observed."""

    def setUp(self):
        self.tree = Path("/nonexistent")
        self.faulted = False
        self.restore = rehearsal.restore
        rehearsal.restore = lambda tree: setattr(self, "faulted", False)
        self.addCleanup(setattr, rehearsal, "restore", self.restore)

    def case(self, expected="rule_code"):
        return [("case", "graph", "a rule", lambda tree: setattr(self, "faulted", True), expected, "Fix it.")]

    def run_with(self, faulted, clean=(0, []), expected="rule_code"):
        check = lambda tree: faulted if self.faulted else clean
        return rehearsal.rehearse(self.tree, {"graph": check}, self.case(expected))

    def test_named_nonzero_finding_and_clean_replay_is_detected(self):
        rows, repairs = self.run_with((1, [{"code": "rule_code", "message": "first\nsecond"}]))
        self.assertEqual([], repairs)
        self.assertTrue(rows[0]["detected"])
        self.assertEqual("first", rows[0]["message"])
        self.assertEqual((1, 0, 0), (rows[0]["exit"], rows[0]["replay_exit"], rows[0]["replay_findings"]))

    def test_zero_exit_with_a_finding_is_not_enforcement(self):
        rows, repairs = self.run_with((0, [{"code": "rule_code", "message": "m"}]))
        self.assertFalse(rows[0]["detected"])
        self.assertEqual(1, len(repairs))

    def test_failure_for_another_reason_does_not_count(self):
        rows, repairs = self.run_with((1, [{"code": "other", "message": "m"}]))
        self.assertFalse(rows[0]["detected"])
        rows, _ = self.run_with((1, []))
        self.assertFalse(rows[0]["detected"])

    def test_unavailable_tool_is_not_a_detection(self):
        rows, repairs = self.run_with((None, []))
        self.assertFalse(rows[0]["detected"])
        self.assertTrue(repairs)

    def test_dirty_baseline_or_replay_is_reported(self):
        stuck = (1, [{"code": "rule_code", "message": "m"}])
        rows, repairs = self.run_with(stuck, clean=stuck)
        self.assertFalse(rows[0]["detected"])
        self.assertIn("baseline", repairs[0])


class Collection(unittest.TestCase):
    def test_nonempty_destination_is_never_reused(self):
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "old.json").write_text("{}")
            with self.assertRaisesRegex(ValueError, "empty"):
                rehearsal.collect(ROOT, Path(folder))
            self.assertEqual(["old.json"], [p.name for p in Path(folder).iterdir()])

    def test_receipt_names_each_case_and_keeps_failures_visible(self):
        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder)
            row = {"rule": "a rule", "case": "case", "layer": "graph", "exit": 0, "codes": [],
                   "replay_exit": 0, "detected": False}
            report = {"claim_boundary": rehearsal.BOUNDARY, "source": None, "revision": None,
                      "cases": [row], "work_items": ["case was not detected."]}
            with redirect_stdout(io.StringIO()):
                rehearsal.save(out, report)
            text = (out / "rehearsal.md").read_text()
            self.assertIn("(review)", text)
            self.assertIn("| a rule | case | graph | 0 | none | 0 | no |", text)
            self.assertIn("- case was not detected.", text)
            report["work_items"].clear()
            with redirect_stdout(io.StringIO()):
                rehearsal.save(out, report)
            self.assertIn("(rehearsed)", (out / "rehearsal.md").read_text())


if __name__ == "__main__":
    unittest.main()
