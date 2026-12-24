"""Fast failure controls for the two POSIX Cargo drivers."""
from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import check
import exercise_inputs


@unittest.skipUnless(os.name == "posix", "POSIX process groups")
class InterruptedChecks(unittest.TestCase):
    def interrupted(self, driver):
        with tempfile.TemporaryDirectory() as directory:
            with (
                mock.patch.object(sys, "argv", [driver.__file__]),
                mock.patch.object(tempfile, "mkdtemp", return_value=directory),
                mock.patch.object(subprocess, "Popen") as start,
                mock.patch.object(os, "killpg") as kill,
                redirect_stdout(io.StringIO()),
            ):
                cargo = start.return_value
                cargo.wait.side_effect = [KeyboardInterrupt(), -signal.SIGKILL]
                with self.assertRaises(KeyboardInterrupt):
                    driver.main()
            receipt = json.loads((Path(directory) / "receipt.json").read_text())
            self.assertEqual(receipt["result"], "not_qualified")
            self.assertTrue(receipt["problem"])
            self.assertTrue(start.call_args.kwargs["start_new_session"])
            kill.assert_called_once_with(cargo.pid, signal.SIGKILL)
            self.assertEqual(cargo.wait.call_count, 2)

    def test_unchanged_check_interrupted(self):
        self.interrupted(check)

    def test_input_check_interrupted(self):
        self.interrupted(exercise_inputs)

    def test_timeout_is_a_failure_even_if_cargo_exits_zero(self):
        def finish_at_timeout(*args, **kwargs):
            kwargs["stdout"].write(b"tiny-fixture-ok\n")
            Path(kwargs["env"]["ADZE_TEST_BUILD_COUNT_FILE"]).write_text("1")
            child = mock.Mock()
            child.wait.side_effect = [subprocess.TimeoutExpired("cargo", 180), 0]
            return child

        with tempfile.TemporaryDirectory() as directory:
            with (
                mock.patch.object(tempfile, "mkdtemp", return_value=directory),
                mock.patch.object(subprocess, "Popen", side_effect=finish_at_timeout),
                mock.patch.object(os, "killpg", side_effect=ProcessLookupError),
                redirect_stdout(io.StringIO()),
            ):
                with self.assertRaises(SystemExit):
                    check.main()
            receipt = json.loads((Path(directory) / "receipt.json").read_text())
            self.assertEqual(receipt["result"], "not_qualified")
            self.assertEqual(len(receipt["runs"]), 1)
            self.assertEqual(receipt["runs"][0]["termination"], "timeout")
            self.assertEqual(receipt["runs"][0]["exit_code"], 0)


if __name__ == "__main__":
    unittest.main()
