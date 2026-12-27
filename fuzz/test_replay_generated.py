"""Run with python3 -m unittest fuzz.test_replay_generated."""

import argparse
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
                "features": sorted(replay.RESOLVED_FEATURES),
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
            [artifact(name, executable="/tmp/reliability_campaign"), *rows[1:], done],
            [*rows, '{"reason":'],
        ):
            with self.subTest(rows=len(bad)), self.assertRaises(ValueError):
                replay.artifacts(bad)

    def test_equal_counts_do_not_let_one_image_stand_in_for_two_suites(self):
        with TemporaryDirectory() as temp:
            directory = Path(temp)
            # A copied image can pass a path-only check and each count.
            a = directory / "reliability_campaign"
            b = directory / "reliability_bounded_nesting"
            a.write_bytes(b"one image")
            b.write_bytes(a.read_bytes())
            seen = {}
            output = directory / "replay.log"
            with output.open("w") as log, patch.object(replay, "run") as run:
                replay.run_suite(log, a.name, a, 1, seen)
                with self.assertRaisesRegex(ValueError, "same executable"):
                    replay.run_suite(log, b.name, b, 1, seen)
                run.assert_called_once()
                b.write_bytes(b"another image")
                replay.run_suite(log, b.name, b, 1, seen)
                self.assertEqual(run.call_count, 2)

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
        summary = ("test result: ok. 8 passed; 0 failed; 0 ignored; "
                   "0 measured; 0 filtered out; finished in 0.01s")
        with TemporaryDirectory() as temp:
            exe = Path(temp) / "test with spaces"
            output = Path(temp) / "continued.log"
            with output.open("w", buffering=1) as log:
                with self.assertRaises(FileNotFoundError):
                    replay.run_suite(log, name, exe, 3, {})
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
                        replay.run_suite(log, name, exe, 1, {})
                self.assertIn("exit 124\n", output.read_text())
                self.assertIn("running 0 tests", output.read_text())
                exe.write_text(f"#!/usr/bin/env python3\nprint({summary!r})\n")
                replay.run_suite(log, name, exe, 3, {})

    def test_mutations_are_bounded_and_replayable(self):
        values = list(replay.mutations(2048, 1071))
        self.assertEqual(len(values), 2048)
        self.assertEqual(values, list(replay.mutations(2048, 1071)))
        self.assertNotEqual(values[:8], list(replay.mutations(8, 0)))
        self.assertTrue(all(len(v) <= replay.MAX_BYTES for v in values))
        self.assertEqual(replay.original_hex(""), b"")
        self.assertEqual(replay.original_hex("00ceBBff"), b"\0\xce\xbb\xff")
        for invalid in ["0", "gg", "00 11", "ff" * 17]:
            with self.assertRaises(argparse.ArgumentTypeError):
                replay.original_hex(invalid)
        for invalid in ["-1", "0", "3", "2049"]:
            with self.assertRaises(argparse.ArgumentTypeError):
                replay.mutation_count(invalid)

    def test_route_report_requires_exact_input_and_outcomes(self):
        empty = "mutation hex= lr=Failed streaming=Recovered\n"
        byte = "mutation hex=ff unsupported=str byte_errors=1\n"
        self.assertEqual(replay.outcome(empty, b""), ["lr=Failed", "streaming=Recovered"])
        self.assertEqual(replay.outcome(empty[:-1] + "\r\n", b""),
                         ["lr=Failed", "streaming=Recovered"])
        self.assertEqual(replay.outcome(byte, b"\xff"), ["unsupported=str"])
        for bad, value in [
            ("", b""), (empty, b"\0"), (empty + empty, b""), (empty[:-5], b""),
            (empty[:-1] + "\r", b""), (empty[:-1] + "\u2028tail\n", b""),
            (empty.replace("hex=", "hex=ff"), b"\xff"), (byte.replace("ff", ""), b""),
            (byte.replace("=1", "=0"), b"\xff"), (byte + empty, b"\xff"),
        ]:
            with self.subTest(raw=bad), self.assertRaises(ValueError):
                replay.outcome(bad, value)

    @unittest.skipUnless(sys.platform == "linux", "requires GNU timeout and util-linux prlimit")
    def test_campaign_rejects_partial_child_or_changed_image(self):
        with TemporaryDirectory() as temp:
            exe = Path(temp) / "native test"
            report = "mutation hex=00 lr=Failed streaming=Failed"
            summary = ("test result: ok. 1 passed; 0 failed; 0 ignored; "
                       "0 measured; 0 filtered out; finished in 0.01s")
            with (Path(temp) / "log").open("w+", buffering=1) as log:
                for code in (
                    f"print({summary!r})",
                    f"print({report!r})",
                    f"print({report!r}); print({summary!r}, end='')",
                    f"print({report!r}); print({summary!r}, end='\\r')",
                    f"print({summary!r}); print({report!r}, end='\\r')",
                    f"print({report!r}); print({summary!r}); raise SystemExit(1)",
                    f"print({report!r}); print({summary!r}); import os; os.unlink(__file__)",
                ):
                    exe.write_text(f"#!/usr/bin/env python3\n{code}\n")
                    exe.chmod(0o700)
                    with self.subTest(code=code), self.assertRaises(
                            (FileNotFoundError, ValueError, subprocess.CalledProcessError)):
                        replay.campaign(log, exe, [b"\0"], 1)
                exe.write_text(f"#!/usr/bin/env python3\nprint({report!r}); print({summary!r})\n")
                exe.chmod(0o700)
                for cases, count in [([], 0), ([b"\0"], 2), ([b"\0"] * 2, 1), ([b"x" * 17], 1)]:
                    with self.assertRaises(ValueError):
                        replay.campaign(log, exe, cases, count)
                replay.campaign(log, exe, [b"\0"], 1)
