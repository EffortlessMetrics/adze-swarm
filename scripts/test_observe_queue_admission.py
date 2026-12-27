"""Exercise the merge group observation against event, API and Git fixtures."""
import copy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import observe_queue_admission as observe

ROOT = Path(__file__).resolve().parents[1]
REPO = "EffortlessMetrics/adze-swarm"
H, G, BASE, OTHER = ("a" * 40, "c" * 40, "b" * 40, "d" * 40)
TREE, STALE_TREE = "e" * 40, "f" * 40

EVENT = {
    "action": "checks_requested",
    "repository": {"full_name": REPO},
    "merge_group": {"head_sha": G, "base_sha": BASE, "base_ref": "refs/heads/main",
                    "head_ref": f"refs/heads/gh-readonly-queue/main/pr-42-{BASE}"},
}
PULL = {
    "number": 42, "state": "OPEN", "isDraft": False, "headRefOid": H, "baseRefName": "main",
    "isCrossRepository": False, "labels": {"nodes": [{"name": "ready"}]},
    "latestOpinionatedReviews": {"pageInfo": {"hasNextPage": False}, "nodes": [{"state": "APPROVED"}]},
    "reviewThreads": {"pageInfo": {"hasNextPage": False, "endCursor": None}, "nodes": [{"isResolved": True}]},
}
CONTENT = {"parents": [BASE], "tree": TREE, "expected_tree": TREE}


class Observation(unittest.TestCase):
    def setUp(self):
        self.event, self.pull, self.content = map(copy.deepcopy, (EVENT, PULL, CONTENT))

    def run_observation(self):
        self.asked = []

        def query(owner, name, number, after):
            self.asked.append(number)
            return {"data": {"repository": {"pullRequest": self.pull}}}

        return observe.observe(self.event, REPO, query, lambda item, head: self.content)

    def codes(self):
        report = self.run_observation()
        self.assertEqual(report["decision"], "refused" if report["refusals"] else "matched")
        self.assertTrue(all(item["next_action"] for item in report["refusals"]))
        return [item["code"] for item in report["refusals"]]

    def test_matching_group_records_h_and_g_separately(self):
        report = self.run_observation()
        self.assertEqual(report["decision"], "matched")
        self.assertEqual((report["live"]["head_sha"], report["group"]["integration_sha"]), (H, G))
        self.assertEqual(report["group"]["base_sha"], BASE)

    def test_queue_ref_suffix_is_never_an_identity(self):
        # GitHub documents the suffix neither as a base nor as a head.
        for suffix in (BASE, G, H, OTHER):
            with self.subTest(suffix=suffix[0]):
                self.event["merge_group"]["head_ref"] = f"refs/heads/gh-readonly-queue/main/pr-42-{suffix}"
                report = self.run_observation()
                self.assertEqual(report["decision"], "matched")
                self.assertEqual(report["group"], {"number": 42, "integration_sha": G, "base_sha": BASE})

    def test_foreign_or_malformed_events_are_refused_before_any_query(self):
        group = self.event["merge_group"]
        for change in (
            lambda e: e["repository"].update(full_name="someone/else"),
            lambda e: e.pop("merge_group"),
            lambda e: e.update(merge_group=None),
            lambda e: e["merge_group"].update(base_ref="refs/heads/release"),
            lambda e: e["merge_group"].update(head_ref="refs/heads/feature/pr-42-" + BASE),
            lambda e: e["merge_group"].update(head_ref=group["head_ref"] + "/extra"),
            lambda e: e["merge_group"].update(head_sha="c" * 7),
            lambda e: e["merge_group"].update(base_sha=None),
            lambda e: e["merge_group"].update(base_sha=G),
        ):
            with self.subTest():
                self.event = copy.deepcopy(EVENT)
                change(self.event)
                self.assertEqual(self.codes(), ["event_invalid"])
                self.assertEqual(self.asked, [])

    def test_live_state_can_withdraw_an_unchanged_head(self):
        for change, code in (
            ({"state": "CLOSED"}, "pr_closed"),
            ({"state": "MERGED"}, "pr_closed"),
            ({"isDraft": True}, "pr_draft"),
            ({"isDraft": None}, "pr_draft"),
            ({"isCrossRepository": True}, "fork_refused"),
            ({"baseRefName": "release"}, "wrong_base"),
            ({"latestOpinionatedReviews": {"pageInfo": {"hasNextPage": False},
                                           "nodes": [{"state": "CHANGES_REQUESTED"}]}}, "changes_requested"),
            ({"reviewThreads": {"pageInfo": {"hasNextPage": False}, "nodes": [{"isResolved": False}]}},
             "findings_open"),
        ):
            with self.subTest(change=change):
                self.pull = {**copy.deepcopy(PULL), **change}
                self.assertEqual(self.codes(), [code])

    def test_unreadable_or_partial_state_is_refused(self):
        for change in (
            {"number": 43}, {"headRefOid": "a" * 7}, {"headRefOid": None}, {"reviewThreads": None}, {"labels": None},
            {"latestOpinionatedReviews": {"pageInfo": {"hasNextPage": True}, "nodes": []}},
            {"reviewThreads": {"pageInfo": {"hasNextPage": True, "endCursor": None}, "nodes": []}},
        ):
            with self.subTest(change=change):
                self.pull = {**copy.deepcopy(PULL), **change}
                self.assertEqual(self.codes(), ["live_state_unavailable"])
        for failure in (subprocess.CalledProcessError(1, "gh"), OSError("no gh"), ValueError("not JSON")):
            with self.subTest(failure=failure):
                def query(*_):
                    raise failure
                report = observe.observe(self.event, REPO, query, lambda *_: self.content)
                self.assertEqual([item["code"] for item in report["refusals"]], ["live_state_unavailable"])

    def pages(self, *pages):
        def query(owner, name, number, after):
            return {"data": {"repository": {"pullRequest": pages[int(after or 0)]}}}
        report = observe.observe(self.event, REPO, query, lambda *_: self.content)
        return [item["code"] for item in report["refusals"]]

    def test_findings_on_a_later_page_count(self):
        first, second = copy.deepcopy(PULL), copy.deepcopy(PULL)
        first["reviewThreads"]["pageInfo"] = {"hasNextPage": True, "endCursor": "1"}
        self.assertEqual(self.pages(first, second), [])
        second["reviewThreads"]["nodes"] = [{"isResolved": False}]
        self.assertEqual(self.pages(first, second), ["findings_open"])
        second["headRefOid"] = OTHER
        self.assertEqual(self.pages(first, second), ["live_state_unavailable"])

    def test_wrong_content_or_an_extra_commit_is_refused(self):
        self.content["tree"] = STALE_TREE
        self.assertEqual(self.codes(), ["content_mismatch"])
        for parents in ([OTHER], [BASE, H], []):
            with self.subTest(parents=parents):
                self.content = {**CONTENT, "parents": parents}
                self.assertEqual(self.codes(), ["group_unsupported"])


class RealGit(unittest.TestCase):
    """Use real commits, with misleading dates, to bind H to G by content."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(temporary.name)
        self.git("init", "-q", "-b", "main")
        self.write("a", "base\n")
        self.fork = self.commit()
        self.git("checkout", "-q", "-b", "topic")
        self.write("b", "reviewed\n")
        self.head = self.commit()
        self.git("checkout", "-q", "main")
        self.write("c", "queued ahead\n")
        self.base = self.commit()

    def git(self, *args, date="2026-01-02T00:00:00Z"):
        env = {**os.environ, "GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date}
        return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid",
                               "-c", "commit.gpgsign=false", *args],
                              check=True, capture_output=True, text=True, env=env).stdout.strip()

    def write(self, name, text):
        Path(name).write_text(text)

    def commit(self, **kwargs):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "change", **kwargs)
        return self.git("rev-parse", "HEAD")

    def squash(self, *heads):
        self.git("checkout", "-q", "--detach", self.base)
        for head in heads:
            self.git("cherry-pick", "--no-commit", head)
        return self.commit()

    def codes(self, integration, head):
        item = {"number": 42, "integration_sha": integration, "base_sha": self.base}
        live = {"pr_number": 42, "head_sha": head, "state": "open", "is_draft": False, "is_fork": False,
                "base_ref": "main", "changes_requested": 0, "open_threads": 0}
        return [entry["code"] for entry in observe.refusals(item, live, observe.integration(item, head))]

    def test_only_the_live_head_matches(self):
        group = self.squash(self.head)
        self.assertEqual(self.codes(group, self.head), [])
        self.git("checkout", "-q", "topic")
        self.write("b", "pushed after review\n")
        newer = self.commit(date="2020-01-01T00:00:00Z")
        self.assertEqual(self.codes(group, newer), ["content_mismatch"])

    def test_a_group_that_carries_another_change_is_refused(self):
        self.git("checkout", "-q", "-b", "other", self.fork)
        self.write("d", "second pull request\n")
        other = self.commit()
        self.assertEqual(self.codes(self.squash(self.head, other), self.head), ["content_mismatch"])

    def test_a_conflicting_head_cannot_match(self):
        group = self.squash(self.head)
        self.git("checkout", "-q", "-b", "conflict", self.fork)
        self.write("c", "conflicts with the base\n")
        self.assertEqual(self.codes(group, self.commit()), ["content_mismatch"])

    def test_a_binary_conflict_cannot_match_the_older_group(self):
        # Git keeps the base's file here, so the conflict's tree equals the group's.
        self.git("checkout", "-q", "main")
        Path("image").write_bytes(b"\0base")
        self.base = self.commit()
        group = self.squash(self.head)
        self.git("checkout", "-q", "topic")
        Path("image").write_bytes(b"\0topic")
        self.assertEqual(self.codes(group, self.commit()), ["content_mismatch"])

    def test_a_reworded_head_matches_by_content(self):
        group = self.squash(self.head)
        self.git("checkout", "-q", "topic")
        self.git("commit", "-q", "--amend", "-m", "reworded")
        reworded = self.git("rev-parse", "HEAD")
        self.assertNotEqual(reworded, self.head)
        self.assertEqual(self.codes(group, reworded), [])


class Entrypoints(unittest.TestCase):
    def test_command_refuses_a_bad_event_and_writes_the_reason(self):
        with tempfile.TemporaryDirectory() as folder:
            event = Path(folder, "event.json")
            event.write_text("{")
            result = subprocess.run(
                [sys.executable, "-B", ROOT / "scripts/observe_queue_admission.py", "--event", event,
                 "--repository", REPO, "--out", Path(folder, "out")], capture_output=True, text=True)
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn("refused event_invalid", result.stdout)
            report = json.loads(Path(folder, "out/observation.json").read_text())
            self.assertEqual(report["decision"], "refused")
            self.assertFalse(Path(folder, "out/live-state.json").exists())

    def test_the_job_runs_the_checker_from_main_and_gates_nothing(self):
        workflow = (ROOT / ".github/workflows/pr-gate.yml").read_text()
        job = workflow.split("  queue-admission:\n", 1)[1].split("\n  docs-gate:", 1)[0]
        self.assertIn("ref: main", job)
        self.assertIn("scripts/observe_queue_admission.py", job)
        self.assertNotIn("permissions:", job)
        self.assertIn("contents: read\n  pull-requests: read\n", workflow)
        self.assertNotIn("queue-admission", workflow.split("  success:\n", 1)[1])


if __name__ == "__main__":
    unittest.main()
