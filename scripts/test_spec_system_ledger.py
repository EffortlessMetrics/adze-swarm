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
        for retired in [".allow/goals/active.toml", ".adze/goals/active.toml"]:
            self.assertFalse((ledger.ROOT / retired).exists(), retired)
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

    def test_primitive_cfg_receipt_has_one_advisory_row(self):
        markdown = (ledger.ROOT / ledger.SUPPORT_PATH).read_text(encoding="utf-8")
        tiers = ledger.support_tiers(markdown)
        profile = "`cfg.nullable_first_follow.v1`"
        surfaces = [surface for surface in tiers if profile in surface]
        self.assertEqual(len(surfaces), 1)
        self.assertEqual(tiers[surfaces[0]], "advisory")
        row = next(line for line in markdown.splitlines() if line.lstrip().startswith("|") and surfaces[0] in line)
        _, _, claim, proof, lane, limits = row.strip().strip("|").split("|")
        self.assertIn("13 primitive CFG cases", claim)
        self.assertIn("cargo build -p adze-glr-core --example conformance_sets", proof)
        self.assertIn("Local advisory only", lane)
        self.assertIn("cfg.nullable_first_follow.v1/receipt.json", limits)

    def test_support_table_rejects_split_and_malformed_rows(self):
        header = "## Feature-to-proof map\n|Surface|Tier|Claim|Proof command|CI lane|Limitations|\n"
        separator = "|---|---|---|---|---|---|\n"
        first = "|Reader|Stable|Reads|test|CI|UTF-8|\n"
        last = "  |Writer|Advisory|Writes|check|Local|LF|\n"
        table = header + separator + first + last
        self.assertEqual(ledger.support_tiers(table), {"Reader": "stable", "Writer": "advisory"})
        for changed, message in [
            (table.replace("Advisory", "**Advisory**"), "unknown support-tier"),
            (table.replace("|Writes", ""), "six cells"),
            (table.replace("Writes", "Writes|extra"), "six cells"),
            (table.replace("Writer", "Reader"), "repeats support surface"),
            (table.replace("Writer", ""), "empty Surface"),
            (table.replace("Writes", ""), "empty Claim"),
            (table.replace("test", ""), "empty Proof command"),
            (table.replace("Local", ""), "empty CI lane"),
            (table.replace("---", "broken"), "separator"),
            (table.replace(last, "Addendum\n" + last), "contiguous"),
        ]:
            with self.subTest(message=message, table=changed), self.assertRaisesRegex(ValueError, message):
                ledger.support_tiers(changed)

    def test_advisory_success_cannot_mask_an_empty_or_partial_scan(self):
        tiers = (ledger.ROOT / ledger.SUPPORT_PATH).read_text(encoding="utf-8")
        count = len(ledger.support_tiers(tiers))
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
        unreadable = dict(
            report, summary=dict(report["summary"], support_tier_rows=0),
            findings=[{"kind": "support_tier", "message": "unknown support-tier level **advisory**"}],
        )
        with self.assertRaisesRegex(ValueError, r"0 of \d+ support rows.*unknown support-tier level"):
            ledger.verify_report(ledger.ROOT, unreadable, self.rows, "check")
        with self.assertRaisesRegex(ValueError, "unknown support-tier level"):
            ledger.verify_report(ledger.ROOT, dict(
                report, findings=unreadable["findings"]
            ), self.rows, "check")
        ledger.verify_report(ledger.ROOT, dict(
            report, findings=[{"kind": "other", "message": "separate advisory"}]
        ), self.rows, "check")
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


class RequirementBlocks(unittest.TestCase):
    """Keep the original statement canaries and check the selected 0.10 inventory."""

    SPEC = "docs/specs/ADZE-SPEC-0003-canonical-parse-document.md"
    EXPECTED = {
        "canonical-parse-product": "All native and compatibility views must derive from AdzeDocument.",
        "parse-document-diagnostics": "Syntax errors, recovery, missing nodes, bad tokens, and ambiguity usually produce a document with diagnostics, and infrastructure failures are separate.",
        "document-local-ids": "NodeId, token IDs, diagnostic IDs, and ambiguity IDs are local to a document and are not stable across reparses unless an explicit incremental mapping says otherwise.",
        "selected-tree-storage": "The document owns the source snapshot, selected tree, diagnostics and parse metadata. It preserves edge order, field IDs on edges, parent relationships, node flags, ranges and separate visible and grammar identities.",
    }
    ALLOWED_FIELDS = {"id", "generation", "status", "statement", "claim_class"}
    NORMATIVE_STATUSES = {
        "draft", "accepted", "deferred", "superseded", "rejected",
        "removed_with_replacement",
    }

    FENCE = "```toml cargo-allow-requirements"

    def read_block(self, path):
        lines = path.read_text(encoding="utf-8").splitlines()
        starts = [i for i, line in enumerate(lines) if line.strip() == self.FENCE]
        self.assertEqual(len(starts), 1, f"expected one requirement block in {path}")
        end = next(i for i in range(starts[0] + 1, len(lines))
                   if lines[i].strip() == "```")
        return tomllib.loads("\n".join(lines[starts[0] + 1:end]))

    def test_block_schema_and_exact_requirements(self):
        block = self.read_block(ledger.ROOT / self.SPEC)
        self.assertEqual("1.0", block["schema_version"])
        requirements = block["requirement"]
        self.assertCountEqual(list(self.EXPECTED), [r["id"] for r in requirements])
        for row in requirements:
            self.assertEqual(self.EXPECTED[row["id"]], row["statement"])

    def test_registered_requirements_and_owner_links(self):
        expected = {
            "ADZE-SPEC-0001": {"production-dependency-closure"},
            "ADZE-SPEC-0003": self.EXPECTED,
            "ADZE-SPEC-0004": {"typed-field-projection", "fallible-typed-extraction"},
            "ADZE-SPEC-0005": {"invalid-input-diagnostics", "structured-recovery"},
            "ADZE-SPEC-0006": {"selected-tree-adapter"},
            "ADZE-SPEC-0007": {"canonical-ambiguity-summary"},
            "ADZE-SPEC-0008": {"versioned-projections"},
            "ADZE-SPEC-0009": {"current-attempt-edit-status"},
            "ADZE-SPEC-0010": {
                "declared-start-identity",
                "lexical-wrapper-identity",
                "shared-language-schema",
            },
            "ADZE-SPEC-0012": {
                "generated-lexer-selection",
                "shared-operator-precedence",
                "optional-parse-clock",
                "single-engine-dispatch",
                "streaming-glr",
                "installed-first-use",
            },
            "ADZE-SPEC-0013": {"checked-query-matching"},
            "ADZE-SPEC-0017": {
                "arena-node-lifetime",
                "bridge-tree-ownership",
                "fallback-tree-borrows",
            },
        }
        artifacts = tomllib.loads((ledger.ROOT / ledger.OUTPUT).read_text(encoding="utf-8"))
        specs = {r["id"]: r for r in artifacts["artifact"] if r["kind"] == "spec"}
        carriers = {path.relative_to(ledger.ROOT).as_posix()
                    for path in (ledger.ROOT / "docs/specs").glob("*.md")
                    if self.FENCE in path.read_text(encoding="utf-8")}
        self.assertEqual({specs[key]["path"] for key in expected}, carriers)
        guide = (ledger.ROOT / "docs/reference/SPEC_SYSTEM.md").read_text(encoding="utf-8")
        for key, ids in expected.items():
            with self.subTest(spec=key):
                self.assertEqual(specs[key]["status"], "accepted")
                path = ledger.ROOT / specs[key]["path"]
                source = path.read_text(encoding="utf-8")
                self.assertTrue(source.startswith(f"# {key}: "))
                self.assertIn("Status: accepted", source.splitlines()[:5])
                block = self.read_block(path)
                self.assertEqual(set(block), {"schema_version", "requirement"})
                self.assertEqual(block["schema_version"], "1.0")
                rows = block["requirement"]
                self.assertCountEqual(list(ids), [r["id"] for r in rows])
                for row in rows:
                    self.assertEqual(set(row), self.ALLOWED_FIELDS)
                    self.assertIs(type(row["generation"]), int)
                    self.assertEqual(row["generation"], 1)
                    self.assertIn(row["status"], self.NORMATIVE_STATUSES)
                    self.assertEqual(row["status"], "accepted")
                    self.assertEqual(row["claim_class"], "runtime_behavior")
                    self.assertIsInstance(row["statement"], str)
                    self.assertTrue(row["statement"].strip())
                    target = f"[{key}#{row['id']}](../specs/{path.name}#normative-requirements)"
                    self.assertIn(target, guide)


if __name__ == "__main__":
    unittest.main()
