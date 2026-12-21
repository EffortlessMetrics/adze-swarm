"""Exercise the benchmark entry point without building Criterion or measuring time."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class BenchmarkRunner(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.name = "run-benchmarks.sh"
        self.caller = self.base / "caller"
        self.caller.mkdir()
        self.env = dict(os.environ, CDPATH=str(self.caller), LOG=str(self.base / "calls"),
                        PATH=str(self.base) + os.pathsep + os.environ["PATH"])
        cargo = self.base / "cargo"
        cargo.write_text("""#!/usr/bin/env bash
location=$PWD
if [[ "$OSTYPE" == msys* ]]; then location=$(pwd -W); fi
printf '%s\\0' "$location" "$@" >> "$LOG"
printf '%s' "${OUTPUT:-}"
exit "${STATUS:-0}"
""", encoding="utf-8")
        cargo.chmod(0o755)

    def checkout(self, name):
        script = self.base / name / "scripts" / self.name
        script.parent.mkdir(parents=True)
        shutil.copyfile(Path(__file__).with_name(self.name), script)
        return script

    def invoke(self, script, option, cwd=None, **settings):
        log = Path(self.env["LOG"])
        log.write_bytes(b"")
        result = subprocess.run(
            ["bash", str(script), option], cwd=cwd or self.caller,
            env={**self.env, **settings}, text=True, capture_output=True, timeout=15)
        return result, log.read_bytes().decode().split("\0")[:-1]

    def test_compile_uses_the_script_checkout_and_preserves_cargo_status(self):
        script = self.checkout("directory with spaces")
        for path in (script, self.name):
            result, args = self.invoke(path, "--no-run", script.parent if path == self.name else None,
                                       STATUS="23")
            self.assertEqual(23, result.returncode, result)
            self.assertTrue(script.parents[1].samefile(args[0]))
            self.assertEqual(["bench", "--locked", "-p", "adze", "--features", "unstable-benches",
                              "--no-run"], args[1:])

    @unittest.skipIf(os.name == "nt", "requires Unix path names and links")
    def test_a_directory_link_cannot_select_a_neighboring_checkout(self):
        other = self.checkout("project")
        selected = self.checkout("project\n")
        for alias, path in (("entry", other), ("entry\n", selected)):
            (self.caller / alias).symlink_to(path.parent, target_is_directory=True)
        result, args = self.invoke(Path("entry\n") / self.name, "--no-run")
        self.assertEqual(0, result.returncode, result)
        self.assertEqual(selected.parents[1], Path(args[0]))
        (self.caller / self.name).symlink_to(selected)
        result, args = self.invoke(self.caller / self.name, "--no-run")
        self.assertNotEqual(0, result.returncode)
        self.assertFalse(args)

    def test_zero_or_repeated_cases_cannot_pass_the_smoke_run(self):
        script = self.checkout("project")
        for output in ("running 0 tests\n", "Testing lexer_arithmetic_expression\nSuccess\n" * 7):
            result, args = self.invoke(script, "--test", OUTPUT=output)
            self.assertNotEqual(0, result.returncode)
            self.assertEqual(["--bench", "simple_bench", "--", "--test"], args[-4:])
            self.assertIn("simple_bench", result.stderr)


if __name__ == "__main__":
    unittest.main()
