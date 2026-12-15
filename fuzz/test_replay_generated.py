"""Run with python3 -m unittest fuzz.test_replay_generated."""

import json
import subprocess
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from fuzz import replay_generated as replay


class GeneratedReplay(unittest.TestCase):
    def test_build_messages_must_cover_the_requested_checkout_and_profile(self):
        def artifact(name, **fields):
            return json.dumps({
                "reason": "compiler-artifact",
                "target": {"name": name, "kind": ["test"],
                           "src_path": str(replay.TESTS / f"{name}.rs")},
                "executable": f"/tmp/{name}",
                "manifest_path": str(replay.TESTS.parent / "Cargo.toml"),
                "features": ["default", *replay.FEATURES],
                **fields,
            })

        rows = [artifact(name) for name in replay.SUITES]
        done = json.dumps({"reason": "build-finished", "success": True})
        self.assertEqual(replay.artifacts([*rows, done]).keys(), replay.SUITES.keys())
        name = next(iter(replay.SUITES))
        for bad in (
            [], rows, [*rows[1:], done], [*rows, rows[0], done],
            [artifact(name, features=["pure-rust"]), *rows[1:], done],
            [artifact(name, manifest_path="elsewhere"), *rows[1:], done],
            [*rows, '{"reason":'],
        ):
            with self.subTest(rows=len(bad)), self.assertRaises(ValueError):
                replay.artifacts(bad)

    def test_seed_identity_and_size_limit_include_raw_bytes(self):
        with TemporaryDirectory() as temp, patch.object(replay, "TESTS", Path(temp)):
            inputs = replay.TESTS / "corpus_1071"
            inputs.mkdir()
            for index in range(12):
                (inputs / str(index)).write_bytes(b"")
            initial = replay.corpus()
            (inputs / "0").write_bytes(b"\xff")
            self.assertNotEqual(replay.corpus(), initial)
            (inputs / "0").write_bytes(b"x" * 4097)
            with self.assertRaises(ValueError):
                replay.corpus()

    @unittest.skipUnless(sys.platform == "linux", "requires GNU timeout and util-linux prlimit")
    def test_nonqualifying_children_leave_evidence(self):
        name = "corpus_replay_1071"
        summary = ("test result: ok. 6 passed; 0 failed; 0 ignored; "
                   "0 measured; 0 filtered out; finished in 0.01s")
        with TemporaryDirectory() as temp:
            exe = Path(temp) / "test with spaces"
            output = Path(temp) / "continued.log"
            with output.open("w", buffering=1) as log:
                with self.assertRaises(FileNotFoundError):
                    replay.run_suite(log, name, exe, 3)
                for code in (
                    "print('running 0 tests')",
                    f"print({summary!r}, end='')",
                    "import os; os.abort()",
                    "import os, signal; os.kill(os.getpid(), signal.SIGTERM)",
                    "import time; time.sleep(60)",
                ):
                    exe.write_text(f"#!/usr/bin/env python3\n{code}\n")
                    exe.chmod(0o700)
                    with self.subTest(code=code), self.assertRaises(subprocess.CalledProcessError):
                        replay.run_suite(log, name, exe, 1)
                self.assertIn("exit 124\n", output.read_text())
                self.assertIn("running 0 tests", output.read_text())
                exe.write_text(f"#!/usr/bin/env python3\nprint({summary!r})\n")
                replay.run_suite(log, name, exe, 3)
