"""End-to-end controls using the same allow-policy parser as the live scan."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import spec_requirement_graph as requirements

PARSER = Path(sys.argv[1]).resolve() if __name__ == "__main__" else None
SPEC = "ADZE-SPEC-0013"
TARGET = SPEC + "#query-selected-tree"
FILE = Path("docs/specs/ADZE-SPEC-0013-query-compatibility.md")


class Requirements(unittest.TestCase):
    def setUp(self):
        fixture = tempfile.TemporaryDirectory()
        self.addCleanup(fixture.cleanup)
        self.root = Path(fixture.name)
        for name in [requirements.PLAN, requirements.OUTPUT]:
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(requirements.ROOT / name, self.root / name)
        shutil.copytree(requirements.ROOT / "docs/specs", self.root / "docs/specs")

    def alter(self, old, new, name=FILE):
        path = self.root / name
        before = path.read_text(encoding="utf-8")
        self.assertIn(old, before)
        path.write_text(before.replace(old, new, 1), encoding="utf-8")

    def parse(self):
        return requirements.collect(self.root, PARSER)

    def test_registered_graph_and_explanation(self):
        report = self.parse()
        result = requirements.explain(report, TARGET)
        self.assertEqual(SPEC, result["document"])
        self.assertEqual(FILE.as_posix(), result["source"]["path"])
        self.assertEqual(TARGET, result["node"]["id"])
        self.assertEqual(1, result["node"]["generation"])
        self.assertEqual("accepted", result["requirement"]["status"])
        self.assertEqual("runtime_behavior", result["requirement"]["claim_class"])
        self.assertIn("selected tree", result["requirement"]["statement"])
        self.assertGreaterEqual(len(report["documents"]), 8)
        self.assertGreaterEqual(len(report["graph"]["requirements"]), 17)
        self.assertFalse(report["graph"]["diagnostics"])
        self.assertFalse(report["graph"]["evidence_claims"])
        with self.assertRaisesRegex(ValueError, "unknown registered"):
            requirements.explain(report, SPEC + "#missing")

    def test_actual_parser_rejects_unsupported_or_malformed_content(self):
        path = self.root / FILE
        text = path.read_text(encoding="utf-8")
        for old, new in [
            ("cargo-allow-requirements", "unknown-fence"),
            ("generation = 1", "generation = 0"),
            ('id = "query-cursor"', 'id = "query-selected-tree"'),
            ('status = "accepted"', 'status = "completed"'),
            ('claim_class = "runtime_behavior"', 'claim_class = "support_promotion"'),
            *[("generation = 1", f'generation = 1\n{key} = "live"')
              for key in ("branch", "worker", "queue", "pull_request", "evidence", "commit")],
        ]:
            with self.subTest(change=new):
                path.write_text(text, encoding="utf-8")
                self.alter(old, new)
                result = subprocess.run([str(PARSER), SPEC, str(FILE)], cwd=self.root,
                                        capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(SPEC, result.stderr)
                self.assertEqual("", result.stdout)

    def test_unregistered_root_and_duplicate_graph_fail(self):
        for args in [[], [SPEC, str(FILE)] * 2]:
            result = subprocess.run([str(PARSER), *args], cwd=self.root, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(b"", result.stdout)

    def test_generation_and_lifecycle_cannot_drift(self):
        path = self.root / FILE
        text = path.read_text(encoding="utf-8")
        for old, new in [("generation = 1", "generation = 2"),
                         ('status = "accepted"', 'status = "deferred"')]:
            path.write_text(text, encoding="utf-8")
            self.alter(old, new)
            with self.assertRaisesRegex(ValueError, "stale or ineligible"):
                self.parse()

    def test_mismatched_owner_is_rejected(self):
        self.alter("# ADZE-SPEC-0013:", "# ADZE-SPEC-0003:")
        with self.assertRaisesRegex(ValueError, "owner"):
            self.parse()

    def test_missing_plan_reference_is_rejected(self):
        self.alter(TARGET, SPEC + "#another-obligation", requirements.PLAN)
        with self.assertRaisesRegex(ValueError, "references differ"):
            self.parse()

    def test_unrelated_or_ambiguous_library_is_rejected(self):
        tree = self.root / "tool"
        library = tree / "target/debug/deps/library.rlib"
        library.parent.mkdir(parents=True)
        library.touch()
        receipt = {"reason": "compiler-artifact", "target": {"name": "allow_policy"},
                   "manifest_path": str(tree / "crates/allow-policy/Cargo.toml"),
                   "filenames": [str(library)]}
        self.assertEqual(library.resolve(), requirements.library([receipt], tree, "allow_policy"))
        for rows in ([], [receipt, receipt], [dict(receipt, manifest_path="unrelated")]):
            with self.assertRaises(ValueError):
                requirements.library(rows, tree, "allow_policy")
        partial = self.root / "partial"
        partial.write_text(json.dumps(receipt), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "incomplete"):
            requirements.build(tree, partial)


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0]], verbosity=2)
