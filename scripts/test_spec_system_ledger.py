#!/usr/bin/env python3
"""Native/current-v2 projection and adoption controls (#916)."""
from __future__ import annotations

import copy
import os
import shutil
import subprocess
from pathlib import Path
import tempfile
import tomllib
import unittest

import spec_system_ledger as ledger


class Projection(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.original = tomllib.loads((ledger.ROOT / ledger.SOURCE).read_text(encoding="utf-8"))
        cls.rows = ledger.project(ledger.ROOT, cls.original)

    def test_profile_and_federation_select_the_checked_derived_ledger(self):
        load = lambda name: tomllib.loads((ledger.ROOT / name).read_text(encoding="utf-8"))
        profile = load(".allow/profiles/spec-system.toml")
        self.assertEqual("current-v2", profile["generation"])
        self.assertNotIn("goals", profile["roots"])
        self.assertNotIn("active_goal_required", profile["requirements"])
        self.assertEqual(ledger.OUTPUT, profile["roots"]["artifact_ledger"])
        self.assertEqual("legacy", profile["import_roots"]["entries"][0]["role"])
        self.assertFalse((ledger.ROOT / ".allow/goals/active.toml").exists())
        active = [r for r in load(".allow/config.toml")["ledgers"]
                  if "spec-system" in r["lanes"] and r["role"] == "canonical"]
        self.assertEqual(1, len(active))
        self.assertEqual(ledger.OUTPUT, active[0]["path"])
        self.assertEqual("cargo-allow-doc-artifacts", active[0]["dialect"])

    def test_every_non_goal_id_path_owner_and_link_target_survives(self):
        expected = {(a["id"], a["path"], a["owner"]) for a in self.original["artifact"]
                    if a["kind"] != "goal"}
        self.assertEqual(expected, {(a["id"], a["path"], a["owner"]) for a in self.rows})
        by_id = {row["id"]: row for row in self.rows}
        self.assertEqual(len(expected), len(self.rows))
        self.assertTrue(any(r["kind"] == "closeout" for r in self.rows))
        self.assertEqual("proposed", by_id["ADZE-SPEC-0019"]["status"])
        self.assertEqual("superseded", by_id["ADR-0007"]["status"])
        self.assertEqual("ADZE-ADR-0009", by_id["ADR-0007"]["superseded_by"])
        for row in self.rows:
            self.assertNotIn("linked_goal", row)
            self.assertNotIn("goals", Path(row["path"]).parts)
            for kind, key in ledger.LINKS.items():
                if key in row:
                    self.assertEqual(kind, by_id[row[key]]["kind"])

    def test_projection_is_current_and_round_trips(self):
        rendered = ledger.render(ledger.ROOT)
        self.assertEqual((ledger.ROOT / ledger.OUTPUT).read_text(encoding="utf-8"), rendered)
        self.assertEqual(self.rows, tomllib.loads(rendered)["artifact"])

    def test_advisory_success_cannot_mask_an_empty_or_partial_scan(self):
        tiers = (ledger.ROOT / "docs/status/SUPPORT_TIERS.md").read_text(encoding="utf-8")
        section = tiers.split("## Feature-to-proof map", 1)[1].split("## How to", 1)[0]
        count = sum(line.startswith("| ") for line in section.splitlines()) - 1
        self.assertGreaterEqual(count, 21)
        kinds = {r["id"]: r["kind"] for r in self.rows}
        links = [
            {"source_id": r["id"], "field": field, "target": target, "target_kind": kinds[target]}
            for r in self.rows for field, target in r.items()
            if field.startswith("linked_") or field in ("supersedes", "superseded_by")
        ]
        self.assertGreater(len(links), 0)
        report = {
            "profile": "spec-system", "command": "check", "status": "passed",
            "source_tree_root": str(ledger.ROOT),
            "artifacts": self.rows, "links": links,
            "summary": {"artifacts": len(self.rows), "links": len(links), "support_tier_rows": count},
        }
        ledger.verify_report(ledger.ROOT, report, self.rows, "check")
        for bad_links in [[], links[1:], links[1:] + [links[1]],
                          [dict(links[0], target_kind="wrong"), *links[1:]]]:
            with self.subTest(length=len(bad_links)), self.assertRaises(ValueError):
                ledger.verify_report(ledger.ROOT, dict(
                    report, links=bad_links, summary=dict(report["summary"], links=len(bad_links))
                ), self.rows, "check")
        for column, value in [
            ("command", "worklist"),
            ("source_tree_root", str(ledger.ROOT.parent)),
            ("artifacts", []),
            ("artifacts", self.rows[:-1] + [self.rows[0]]),
            ("summary", dict(report["summary"], support_tier_rows=count - 1)),
        ]:
            with self.subTest(column=column), self.assertRaises(ValueError):
                ledger.verify_report(ledger.ROOT, {**report, column: value}, self.rows, "check")

    def test_stale_explain_is_rejected_before_fetch_or_execution(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            (root / "scripts").mkdir()
            for script in ["spec-system.sh", "spec_system_ledger.py"]:
                shutil.copy(ledger.ROOT / "scripts" / script, root / "scripts")
            for name in [ledger.SOURCE, ledger.LEGACY]:
                path = root / name
                path.parent.mkdir(parents=True)
                path.write_text(
                    'owner="docs"\n[[artifact]]\nid="A"\nkind="spec"\nowner="docs"\n'
                    'status="accepted"\npath="a.md"\nlinks_to=[]\n', encoding="utf-8")
            (root / "a.md").write_text("Created: 2026-01-10\n", encoding="utf-8")
            (root / ledger.OUTPUT).write_text("stale", encoding="utf-8")
            result = subprocess.run(
                ["bash", "scripts/spec-system.sh", "explain", "A"], cwd=root, text=True,
                env={**os.environ, "ADZE_CARGO_ALLOW_SOURCE": str(root / "missing")},
                capture_output=True, check=False)
            self.assertNotEqual(0, result.returncode)
            self.assertEqual("", result.stdout)
            self.assertIn(f"Stale {ledger.OUTPUT}", result.stderr)

    def test_unprojected_native_link_drift_is_detected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in [ledger.SOURCE, ledger.LEGACY]:
                path = root / name
                path.parent.mkdir(parents=True)
                path.write_text('[[artifact]]\nid="X"\nlinks_to=["A","B"]\n', encoding="utf-8")
            (root / ledger.LEGACY).write_text('[[artifact]]\nid="X"\nlinks_to=["A","C"]\n', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "differs"):
                ledger.render(root)

    def test_duplicates_and_goals_cannot_hide_non_goals(self):
        first = self.original["artifact"][0]
        with self.assertRaisesRegex(ValueError, "duplicate"):
            ledger.project(ledger.ROOT, {"artifact": [first, first]})
        for field, value in [("kind", "goal"), ("path", ".adze/goals/active.toml")]:
            bad = copy.deepcopy(first)
            bad[field] = value
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "goal"):
                ledger.project(ledger.ROOT, {"artifact": [bad]})


if __name__ == "__main__":
    unittest.main()
