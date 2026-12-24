"""Exercise the benchmark entry point without building Criterion or measuring time."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


# Explicitly separate this fixture from the shell inventory. A missing target,
# a misplaced case or a changed argument must be visible to the launcher tests.
CASES = {
    "simple_bench": [
        "lexer_arithmetic_expression", "lexer_long_expression", "lexer_nested_expression",
        "lexer_simple_program", "lexer_complex_program", "lexer_long_identifier", "lexer_many_tokens",
    ],
    "glr_parser_bench": [
        "parse_simple_expression", "parse_deeply_nested", "parse_five_alternatives",
        "parse_highly_ambiguous", "parse_mixed_forks",
    ],
    "pure_rust_bench": ["runtime_v4/parse_tree", "runtime_v4/parse_document"],
    "runtime_parse_serialize_bench": [
        "rt_parse_small_input", "rt_parse_medium_input", "rt_parse_large_input",
        "rt_serialize_json", "rt_serialize_sexpr", "rt_visitor_traversal", "rt_tree_construction",
    ],
    "parser_benchmark": [
        f"runtime_expression/parse_{kind}"
        for kind in ("simple_expr", "complex_expr", "deeply_nested", "large_expr")
    ],
    "parser_bench": [
        "lexer_simple", "lexer_complex", "lexer_with_errors", "parser_simple", "parser_expression",
    ],
    "incremental_simple": [
        f"runtime_letters/{edit}/{size}" for size in (10, 50, 100)
        for edit in ("initial", "replace_reuse", "delete_fallback")
    ],
    "incremental_parsing": [
        f"runtime_spaced_letters/{edit}/{size}" for size in (10, 50, 100, 500)
        for edit in ("initial_parse", "delete_fallback")
    ] + [f"runtime_delete_location/delete_fallback/{pos}" for pos in ("start", "middle", "end")],
    "incremental_benchmark": [
        f"runtime_arithmetic/{edit}/{size}" for size in (10, 50, 100)
        for edit in ("initial_parse", "widen_fallback")
    ] + [f"runtime_arithmetic_location/widen_fallback/{pos}" for pos in ("start", "middle", "end")],
}


class BenchmarkRunner(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.name = "run-benchmarks.sh"
        self.caller = self.base / "caller"
        self.caller.mkdir()
        self.env = dict(os.environ, CDPATH=str(self.caller), LOG=str(self.base / "calls"),
                        OUTPUT="", STATUS="", CASE_DIR="", FAIL_TARGET="",
                        PATH=str(self.base) + os.pathsep + os.environ["PATH"])
        cargo = self.base / "cargo"
        cargo.write_text("""#!/usr/bin/env bash
location=$PWD
if [[ "$OSTYPE" == msys* ]]; then location=$(pwd -W); fi
printf '%s\\0' "$location" "$@" >> "$LOG"
if [[ -n "$CASE_DIR" ]]; then
    cat "$CASE_DIR/$8" || exit 1
    if [[ "$8" == "$FAIL_TARGET" ]]; then exit 23; fi
    exit 0
fi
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

    def outputs(self):
        directory = self.base / "case outputs"
        directory.mkdir()
        for target, names in CASES.items():
            report = "".join(f"Testing {name}\r\nSuccess\r\n\r\n" for name in names)
            (directory / target).write_bytes(report.encode())
        return directory

    def assert_smoke_calls(self, script, args, targets):
        expected = []
        for target in targets:
            # Git Bash reports the checkout using native Windows paths.
            self.assertLess(len(expected), len(args))
            self.assertTrue(script.parents[1].samefile(args[len(expected)]))
            expected.extend([args[len(expected)], "bench", "--locked", "-p", "adze", "--features",
                             "unstable-benches", "--bench", target, "--", "--test"])
        self.assertEqual(expected, args)

    def test_smoke_runs_each_runtime_target(self):
        script = self.checkout("project λ")
        result, args = self.invoke(script, "--test", CASE_DIR=str(self.outputs()))
        self.assertEqual(0, result.returncode, result)
        self.assert_smoke_calls(script, args, CASES)
        self.assertEqual(59, result.stdout.splitlines().count("Success"))

    def test_valid_output_cannot_mask_a_late_cargo_failure(self):
        script = self.checkout("project")
        result, args = self.invoke(script, "--test", CASE_DIR=str(self.outputs()),
                                   FAIL_TARGET="incremental_parsing")
        self.assertEqual(23, result.returncode, result)
        self.assert_smoke_calls(script, args, list(CASES)[:-1])
        self.assertIn("Testing runtime_delete_location/delete_fallback/end\nSuccess", result.stdout)

    def test_last_target_rejects_a_case_from_another_target(self):
        script = self.checkout("project")
        directory = self.outputs()
        last = directory / "incremental_benchmark"
        missing, misplaced = CASES[last.name][-1], CASES["incremental_parsing"][-1]
        last.write_bytes(last.read_bytes().replace(missing.encode(), misplaced.encode()))
        result, args = self.invoke(script, "--test", CASE_DIR=str(directory))
        self.assertNotEqual(0, result.returncode)
        self.assert_smoke_calls(script, args, CASES)
        self.assertIn(f"{last.name} missing case {missing}", result.stderr)
        self.assertIn(f"{last.name} unexpected or repeated case {misplaced}", result.stderr)


if __name__ == "__main__":
    unittest.main()
