#!/usr/bin/env python3
"""Run the PR Plan workflow shell locally with real Git and a forced xtask failure."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WORKFLOW = (ROOT / ".github/workflows/pr-plan.yml").read_text(encoding="utf-8")


def script(step: str) -> str:
    block = WORKFLOW.split(f"        id: {step}\n", 1)[1].split("\n      - ", 1)[0]
    return textwrap.dedent(block.split("        run: |\n", 1)[1])


class PlannerWorkflow(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        self.env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
        self.outputs = self.root / "outputs"
        self.summary = self.root / "summary"
        self.plan = self.root / "target/ci/ci-plan.json"
        (self.root / "scripts/ci").mkdir(parents=True)
        shutil.copy(ROOT / "scripts/ci/pr-plan.py", self.root / "scripts/ci")
        self.git("init", "-q")
        self.git("commit", "--allow-empty", "-m", "base")
        (self.root / "README.md").write_text("docs", encoding="utf-8")
        self.git("add", "README.md")
        self.git("commit", "-m", "head")

    def git(self, *args: str) -> str:
        return subprocess.check_output(
            ["git", "-c", "user.name=Planner", "-c", "user.email=planner@example.invalid",
             *args], cwd=self.root, env=self.env, text=True,
        ).strip()

    def shell(self, body: str, **variables: str) -> subprocess.CompletedProcess[str]:
        env = {**self.env, "GITHUB_OUTPUT": str(self.outputs),
               "GITHUB_STEP_SUMMARY": str(self.summary), **variables}
        return subprocess.run(["bash", "-c", "cargo() { return 1; }\n" + body],
                              cwd=self.root, env=env, capture_output=True, text=True)

    def test_dispatch_without_origin_writes_one_verified_base(self) -> None:
        result = self.shell(script("shas"), EVENT_NAME="workflow_dispatch")
        self.assertEqual(result.returncode, 0, result)
        self.assertEqual(self.outputs.read_text().splitlines(), [
            "base=" + self.git("rev-parse", "HEAD^"), "head=" + self.git("rev-parse", "HEAD"),
        ])

    def group(self, base: str, head: str) -> subprocess.CompletedProcess[str]:
        return self.shell(script("shas"), EVENT_NAME="merge_group",
                          MERGE_GROUP_BASE_SHA=base, MERGE_GROUP_HEAD_SHA=head)

    def test_payload_fields_and_history_are_wired(self) -> None:
        checkout = WORKFLOW.split("uses: actions/checkout@", 1)[1].split("\n      - ", 1)[0]
        self.assertIn("fetch-depth: 0", checkout)
        self.assertIn("EVENT_NAME: ${{ github.event_name }}", WORKFLOW)
        self.assertIn("MERGE_GROUP_BASE_SHA: ${{ github.event.merge_group.base_sha }}", WORKFLOW)
        self.assertIn("MERGE_GROUP_HEAD_SHA: ${{ github.event.merge_group.head_sha }}", WORKFLOW)
        self.assertIn("PR_BASE_SHA: ${{ github.event.pull_request.base.sha }}", WORKFLOW)
        self.assertIn("PR_HEAD_SHA: ${{ github.event.pull_request.head.sha }}", WORKFLOW)

    def test_pull_request_can_target_a_head_other_than_the_checkout(self) -> None:
        base, head = self.git("rev-parse", "HEAD^"), self.git("rev-parse", "HEAD")
        self.git("commit", "--allow-empty", "-m", "checkout")
        result = self.shell(script("shas"), EVENT_NAME="pull_request",
                            PR_BASE_SHA=base, PR_HEAD_SHA=head)
        self.assertEqual(result.returncode, 0, result)
        self.assertEqual(self.outputs.read_text().splitlines(), ["base=" + base, "head=" + head])

    def test_merge_group_keeps_its_changes_when_main_catches_up(self) -> None:
        base = self.git("rev-parse", "HEAD^")
        # Cover two commits so substituting HEAD^ also misses a change.
        (self.root / "second.md").write_text("more docs", encoding="utf-8")
        self.git("add", "second.md")
        self.git("commit", "-m", "another change in the same group")
        head = self.git("rev-parse", "HEAD")
        self.git("update-ref", "refs/remotes/origin/main", head)
        result = self.group(base, head)
        self.assertEqual(result.returncode, 0, result)
        resolved = dict(line.split("=", 1) for line in self.outputs.read_text().splitlines())
        result = self.shell(script("classify"), BASE_SHA=resolved["base"],
                            HEAD_SHA=resolved["head"], PR_LABELS_JSON="null")
        self.assertEqual(result.returncode, 0, result)
        plan = json.loads(self.plan.read_text())
        self.assertEqual(plan["changed"]["files"], ["README.md", "second.md"])
        self.assertEqual((plan["base"], plan["head"]), (base, head))
        self.assertIn("docs_only=true", self.outputs.read_text().splitlines())

    def test_merge_group_must_match_checkout_and_have_its_history(self) -> None:
        base, head = self.git("rev-parse", "HEAD^"), self.git("rev-parse", "HEAD")
        other = self.git("commit-tree", "HEAD^{tree}", "-m", "unrelated")
        for pair in [("", head), (base, "HEAD"), (base, base), ("0" * 40, head), (other, head)]:
            with self.subTest(pair=pair):
                result = self.group(*pair)
                self.assertNotEqual(result.returncode, 0, result)
                self.assertFalse(self.outputs.exists())

    def test_null_labels_still_allow_fallback(self) -> None:
        result = self.shell(script("classify"), BASE_SHA="HEAD^", HEAD_SHA="HEAD",
                            PR_LABELS_JSON="null")
        self.assertEqual(result.returncode, 0, result)
        plan = json.loads(self.plan.read_text())
        self.assertEqual(plan["labels"], [])
        self.assertEqual(plan["changed"]["files"], ["README.md"])
        self.assertIn("docs_only=true", self.outputs.read_text().splitlines())
        self.assertIn("Estimated LEM", self.summary.read_text())

    def test_fallback_cannot_mask_unavailable_history(self) -> None:
        result = self.shell(script("classify"), BASE_SHA="missing", HEAD_SHA="HEAD",
                            PR_LABELS_JSON="[]")
        self.assertNotEqual(result.returncode, 0, result)
        self.assertIn("missing", result.stderr)
        for path in [self.plan, self.outputs, self.summary]:
            self.assertFalse(path.exists(), path)

    def test_docs_only_rejects_an_unclassified_source_moved_into_docs(self) -> None:
        (self.root / "example/src").mkdir(parents=True)
        (self.root / "example/src/arithmetic.rs").write_text("example")
        self.git("add", "example/src/arithmetic.rs")
        self.git("commit", "-m", "example")
        (self.root / "docs").mkdir()
        self.git("mv", "example/src/arithmetic.rs", "docs/arithmetic.md")
        self.git("commit", "-m", "move into docs")
        result = self.shell(script("classify"), BASE_SHA="HEAD^", HEAD_SHA="HEAD",
                            PR_LABELS_JSON="[]")
        self.assertEqual(result.returncode, 0, result)
        self.assertIn("docs_only=false", self.outputs.read_text().splitlines())

    def test_stale_plan_is_not_published_on_failure(self) -> None:
        self.plan.parent.mkdir(parents=True)
        self.plan.write_text('{"changed": {"areas": ["docs"]}}')
        result = self.shell(script("classify"), BASE_SHA="HEAD^", HEAD_SHA="missing",
                            PR_LABELS_JSON="[]")
        self.assertNotEqual(result.returncode, 0, result)
        self.assertFalse(self.outputs.exists())
        upload = WORKFLOW.split("      - name: Upload ci-plan.json\n", 1)[1]
        self.assertNotIn("if: always()", upload.split("\n      - ", 1)[0])

    def test_existing_label_array_survives_fallback(self) -> None:
        result = self.shell(script("classify"), BASE_SHA="HEAD^", HEAD_SHA="HEAD",
                            PR_LABELS_JSON='["full-ci", "coverage"]')
        self.assertEqual(result.returncode, 0, result)
        self.assertEqual(json.loads(self.plan.read_text())["labels"], ["full-ci", "coverage"])


if __name__ == "__main__":
    unittest.main()
