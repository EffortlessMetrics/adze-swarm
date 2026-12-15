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
        body = script("shas").replace("${{ github.event_name }}", "workflow_dispatch")
        result = self.shell(body)
        self.assertEqual(result.returncode, 0, result)
        self.assertEqual(self.outputs.read_text().splitlines(), [
            "base=" + self.git("rev-parse", "HEAD^"), "head=" + self.git("rev-parse", "HEAD"),
        ])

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
