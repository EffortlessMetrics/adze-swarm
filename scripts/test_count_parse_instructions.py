#!/usr/bin/env python3
"""Check how counts are compared, without building or running a parser."""

import importlib.util
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "count_parse_instructions", Path(__file__).with_name("count-parse-instructions.py")
)
counter = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(counter)


class Compare(unittest.TestCase):
    def results(self, expected, counts, limit=2):
        rows, slower, faster = counter.compare(expected, counts, limit)
        return [row[-1] for row in rows], slower, faster

    def test_only_a_change_above_the_limit_is_slower(self):
        self.assertEqual(self.results({"a": 1000}, {"a": 1020}), (["ok"], [], []))
        self.assertEqual(self.results({"a": 1000}, {"a": 1021}), (["slower"], ["a"], []))

    def test_a_large_gain_is_reported_but_is_not_slower(self):
        self.assertEqual(self.results({"a": 1000}, {"a": 500}), (["faster"], [], ["a"]))

    def test_a_case_without_a_partner_does_not_pass(self):
        self.assertEqual(
            self.results({"a": 1}, {"b": 1}), (["not run", "no expected count"], ["a", "b"], [])
        )

    def test_every_case_has_an_expected_count_and_a_source(self):
        cases = {f"{engine}/{language}" for language, (engine, _) in counter.CASES.items()}
        recorded = counter.json.loads(counter.EXPECTED.read_text())
        self.assertEqual(recorded["instructions"].keys(), cases)
        for _, source in counter.CASES.values():
            self.assertTrue((counter.CRATE / "sources" / source).is_file(), source)


if __name__ == "__main__":
    unittest.main()
