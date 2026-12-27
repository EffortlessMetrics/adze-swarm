"""Check the rule rehearsal offline. No pinned tool or network is needed."""
from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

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
        self.assertEqual(step[1].count("continue-on-error: true"), 2)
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

    def test_tracked_ignored_files_survive_replay(self):
        ignored = subprocess.check_output(
            ["git", "ls-files", "-ci", "--exclude-standard", "-z"], cwd=ROOT).split(b"\0")
        original = {name for name in ignored if name}
        rehearsal.restore(self.tree)
        tracked = subprocess.check_output(["git", "ls-files", "-z"], cwd=self.tree).split(b"\0")
        self.assertEqual(set(), original.difference(tracked))

    def test_repository_overrides_are_refused_before_running_git(self):
        with mock.patch("subprocess.run") as run:
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR"]:
                with self.subTest(name=name), mock.patch.dict(os.environ, {name: "/unused"}):
                    with self.assertRaisesRegex(ValueError, name):
                        rehearsal.restore(self.tree)
            run.assert_not_called()

    def test_restore_requires_a_rehearsal_copy(self):
        with tempfile.TemporaryDirectory() as folder:
            tree = Path(folder) / "tree"
            tree.mkdir()
            with mock.patch("subprocess.run") as run:
                with self.assertRaisesRegex(ValueError, "scratch"):
                    rehearsal.restore(tree)
                run.assert_not_called()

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

    def test_ledger_edits_cannot_reach_a_sibling_or_an_untracked_copy(self):
        sibling = self.tree.parent / "private.md"
        sibling.write_text("PRIVATE-PROPOSAL\n")
        stray = self.tree / "untracked.md"
        stray.write_text(sibling.read_text())
        self.addCleanup(rehearsal.restore, self.tree)
        derived = self.tree / rehearsal.DERIVED
        for bad in [sibling.as_posix(), "../private.md", "docs/../../private.md",
                    "untracked.md", "./untracked.md", "docs", ".git/config"]:
            with self.subTest(path=bad):
                derived.write_text('[[artifact]]\nid = "PRIVATE-PROPOSAL"\nkind = "proposal"\n'
                                   f'path = "{bad}"\n')
                with self.assertRaisesRegex(ValueError, "scratch"):
                    rehearsal.hide_identity(self.tree)
                self.assertEqual("PRIVATE-PROPOSAL\n", sibling.read_text())
                self.assertEqual("PRIVATE-PROPOSAL\n", stray.read_text())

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
        rows, repairs, _ = self.run_with((1, [{"code": "rule_code", "message": "first\nsecond"}]))
        self.assertEqual([], repairs)
        self.assertTrue(rows[0]["detected"])
        self.assertEqual("first", rows[0]["message"])
        self.assertEqual((1, 0, 0), (rows[0]["exit"], rows[0]["replay_exit"], rows[0]["replay_findings"]))

    def test_zero_exit_with_a_finding_is_not_enforcement(self):
        rows, repairs, _ = self.run_with((0, [{"code": "rule_code", "message": "m"}]))
        self.assertFalse(rows[0]["detected"])
        self.assertEqual(1, len(repairs))

    def test_failure_for_another_reason_does_not_count(self):
        rows, repairs, _ = self.run_with((1, [{"code": "other", "message": "m"}]))
        self.assertFalse(rows[0]["detected"])
        rows, _, _ = self.run_with((1, []))
        self.assertFalse(rows[0]["detected"])

    def test_unavailable_tool_is_not_a_detection(self):
        rows, repairs, _ = self.run_with((None, []))
        self.assertFalse(rows[0]["detected"])
        self.assertTrue(repairs)

    def test_exit_signal_or_empty_message_is_not_a_named_detection(self):
        for status, message in [(2, "fault"), (-9, "fault"), (1, "  ")]:
            with self.subTest(status=status):
                rows, _, _ = self.run_with((status, [{"code": "rule_code", "message": message}]))
                self.assertFalse(rows[0]["detected"])

    def test_report_quotes_the_expected_finding(self):
        rows, _, _ = self.run_with((1, [{"code": "other", "message": "unrelated"},
                                     {"code": "rule_code", "message": "expected"}]))
        self.assertEqual("expected", rows[0]["message"])

    def test_failing_baseline_cannot_credit_later_detection(self):
        results = iter([(1, []), (1, [{"code": "rule_code", "message": "fault"}]), (0, [])])
        rows, repairs, _ = rehearsal.rehearse(self.tree, {"graph": lambda tree: next(results)}, self.case())
        self.assertIn("baseline", repairs[0])
        self.assertFalse(any(row["detected"] for row in rows))

    def test_known_overlap_does_not_stop_or_satisfy_a_case(self):
        known = {"code": "seam_overlap", "message": "a overlaps b"}
        new = {"code": "seam_overlap", "message": "c overlaps d"}
        start = (1, [known])
        rows, repairs, baseline = self.run_with((1, [known, new]), clean=start, expected="seam_overlap")
        self.assertEqual([], repairs)
        self.assertEqual("c overlaps d", rows[0]["message"])
        self.assertEqual({"graph": {"exit": 1, "findings": [known]}}, baseline)
        rows, _, _ = self.run_with(start, clean=start, expected="seam_overlap")
        self.assertFalse(rows[0]["detected"])

    def test_replay_must_return_to_the_known_findings(self):
        known = {"code": "seam_overlap", "message": "a overlaps b"}
        for after in ((0, []), (1, [known, known]), (1, [dict(known, message="other")])):
            with self.subTest(after=after):
                results = iter([(1, [known]), (1, [known, {"code": "rule_code", "message": "m"}]), after])
                rows, _, _ = rehearsal.rehearse(self.tree, {"graph": lambda tree: next(results)}, self.case())
                self.assertFalse(rows[0]["detected"])

    def test_dirty_baseline_or_replay_is_reported(self):
        stuck = (1, [{"code": "rule_code", "message": "m"}])
        rows, repairs, _ = self.run_with(stuck, clean=stuck)
        self.assertFalse(rows[0]["detected"])
        self.assertIn("baseline", repairs[0])


class Reports(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.tree = Path(folder.name).resolve() / "tree"
        self.tree.mkdir()
        self.adapter = self.tree.parent / "adapter"
        self.adapter.write_bytes(b"adapter")

    def test_zero_exit_requires_a_new_complete_pinned_report(self):
        path = self.tree.parent / "check.json"
        valid = {"schema_version": 1, "profile": "spec-system", "command": "check",
                 "tool": "cargo-allow", "mode": "blocking", "status": "passed",
                 "failed": False, "source_tree_root": str(self.tree), "findings": [],
                 "summary": {"findings": 0, "blocking_eligible_findings": 0,
                             "advisory_findings": 0}, "artifacts": [], "links": []}
        for fresh in [None, "{", json.dumps(valid),
                      json.dumps(dict(valid, source_tree_root=str(self.tree.parent))),
                      json.dumps(dict(valid, command="worklist"))]:
            with self.subTest(fresh=fresh):
                path.write_text(json.dumps(valid))

                def command(*args, **kwargs):
                    self.assertFalse(path.exists())
                    if fresh is not None:
                        path.write_text(fresh)
                    return subprocess.CompletedProcess([], 0)

                with mock.patch("subprocess.run", command):
                    with self.assertRaises(ValueError):
                        rehearsal.pinned(Path("fake-tool"), self.tree)

    def test_graph_uses_actual_exit_and_both_fresh_outputs(self):
        pair = ({"findings": [{"code": "rule", "message": "problem"}]}, {"work": ["rule"]})
        out = self.tree / rehearsal.spec_graph.REPORTS
        out.mkdir(parents=True)
        files = [out / "spec-graph.json", out / "spec-graph-worklist.json"]
        for status, count, corrupt in [(1, 2, False), (0, 2, False), (2, 2, False),
                                       (1, 1, False), (1, 2, True)]:
            with self.subTest(status=status, count=count, corrupt=corrupt):
                for path, data in zip(files, pair):
                    path.write_text(json.dumps(data))

                def command(args, cwd, **kwargs):
                    self.assertEqual(self.tree, cwd)
                    self.assertIn("scripts/spec_graph.py", args)
                    self.assertFalse(any(path.exists() for path in files))
                    for path, data in zip(files[:count], pair):
                        path.write_text(json.dumps({} if corrupt else data))
                    return subprocess.CompletedProcess(args, status)

                with mock.patch("subprocess.run", side_effect=command) as ran, \
                     mock.patch.object(rehearsal.spec_graph, "inspect", return_value=pair):
                    if status == 1 and count == 2 and not corrupt:
                        self.assertEqual((1, pair[0]["findings"]),
                                         rehearsal.graph(self.adapter, self.tree, "revision"))
                    else:
                        with self.assertRaises(ValueError):
                            rehearsal.graph(self.adapter, self.tree, "revision")
                    ran.assert_called_once()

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
            self.assertIn("(review)", (out / "rehearsal.md").read_text())


if __name__ == "__main__":
    unittest.main()
