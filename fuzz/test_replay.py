"""Regression checks for stable replay. Run python3 -m unittest fuzz.test_replay."""

import os
from pathlib import Path
from subprocess import CompletedProcess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from fuzz import replay


class ReplayTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory(prefix="replay in ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        root = patch.object(replay, "ROOT", self.root)
        root.start()
        self.addCleanup(root.stop)

    def run_fixture(self, name, samples, output_for):
        def execute(args, **kwargs):
            self.assertEqual(args[0], "target")
            self.assertEqual(kwargs["timeout"], 30)
            output = b"".join(
                b"Executed " + os.fsencode(path) + b" in 1 ms\n"
                for path in output_for(args[1:])
            )
            return CompletedProcess(args, 0, stdout=output)

        with patch.object(replay.subprocess, "run", side_effect=execute):
            return replay.replay(name, "target", samples, self.root)

    def test_current_directories_do_not_hide_pre_rename_corpora(self):
        for name in (
            "fuzz_concurrency_env",
            "fuzz_concurrency_parse",
            "fuzz_concurrency_init_classifier",
        ):
            with self.subTest(target=name):
                current = self.root / "corpus" / name
                old = current.with_name(name + "_core")
                old.mkdir(parents=True)
                (old / "seed").write_bytes(b"1")
                def count():
                    return self.run_fixture(name, [], lambda paths: paths)

                self.assertEqual(count(), 1)
                current.mkdir()
                self.assertEqual(count(), 1)
                (current / "seed").write_bytes(b"2")
                self.assertEqual(count(), 2)

    def test_success_requires_each_input_to_be_acknowledged(self):
        samples = [self.root / "a", self.root / "b"]
        for bad_output in (lambda _: [], lambda paths: [paths[0], paths[0]]):
            with self.assertRaises(RuntimeError):
                self.run_fixture("fuzz_parser", samples, bad_output)
