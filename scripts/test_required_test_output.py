#!/usr/bin/env python3
"""Execute the required scripts with real libtest selections (#995).

The process fixtures require bash and rustc. Only Cargo's dispatch and the
unrelated formatting / clippy and shell-self-test prerequisites are replaced.
The gate and advisory scripts and both output guards are copied unchanged. The validator
prerequisite has its own compiled 15-test harness so the original core/doctest
selections remain independent. Producers are compiled Rust harnesses, not text
that imitates a test summary. Run: python3 scripts/test_required_test_output.py

The RequiredSummaryContracts class separately exercises the shared Bash parser
with explicit terminal-summary fixtures; it does not claim Rust execution.
Run without rustc: python3 scripts/test_required_test_output.py RequiredSummaryContracts
"""
from __future__ import annotations

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
SCRIPTS = ("ci-supported.sh", "ci-product-stable.sh")


class RequiredSummaryContracts(unittest.TestCase):
    """A successful wrapper cannot turn a reported failed target into proof."""

    PASS = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
    EMPTY = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
    FAIL = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n"

    def run_guard(self, output: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["bash", "-euo", "pipefail", "-c",
             'source "$1"; required_test_output "$(cat)" "summary fixture"',
             "required-test-output", str(ROOT / "scripts/lib/required-test-output.sh")],
            input=output, capture_output=True, text=True, timeout=10,
        )

    def test_success_with_auxiliary_empty_targets_passes(self) -> None:
        for output in (self.EMPTY + self.PASS, self.PASS + self.EMPTY):
            with self.subTest(output=output):
                result = self.run_guard(output)
                self.assertEqual(0, result.returncode, result.stdout + result.stderr)

    def test_zero_ignored_and_missing_results_are_rejected(self) -> None:
        ignored = self.EMPTY.replace("0 ignored", "1 ignored")
        for output in ("", "running 1 test\n", self.EMPTY, ignored):
            with self.subTest(output=output):
                result = self.run_guard(output)
                self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)

    def test_passing_tests_with_ignored_tests_are_not_vacuous(self) -> None:
        result = self.run_guard(self.PASS.replace("0 ignored", "1 ignored"))
        self.assertEqual(0, result.returncode, result.stdout + result.stderr)

    def test_wrapper_success_cannot_hide_failed_target(self) -> None:
        for output in (self.PASS + self.FAIL, self.FAIL + self.PASS):
            with self.subTest(output=output):
                result = self.run_guard(output)
                self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)

    def test_success_label_cannot_hide_nonzero_failure_count(self) -> None:
        result = self.run_guard(self.FAIL.replace("FAILED", "ok"))
        self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)


class RequiredScriptProcesses(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.temp = tempfile.TemporaryDirectory(prefix="adze-required-test-output-")
        cls.root = Path(cls.temp.name)
        scripts = cls.root / "scripts"
        (scripts / "lib").mkdir(parents=True)
        (cls.root / "bin").mkdir()
        for script in (*SCRIPTS, "ci-product.sh", "lib/required-test-output.sh", "run-required-test.py"):
            shutil.copy2(ROOT / "scripts" / script, scripts / script)
        (scripts / "fmt-workspace.sh").write_text("#!/bin/sh\nexit 0\n")
        (scripts / "fmt-workspace.sh").chmod(0o755)
        # This unrelated self-test has its own required invocation and controls.
        # Keep this fixture focused on the original native core/doctest cases;
        # do not recursively run another complete shell-contract suite here.
        (scripts / "test_support_tier_qualification.py").write_text(
            "# Neutral prerequisite only inside this owned fixture.\nraise SystemExit(0)\n"
        )
        validator = cls.root / "validator.rs"
        validator.write_text("".join(
            f"#[test] fn prerequisite_{index}() {{}}\n" for index in range(15)
        ))
        harness = cls.root / "harness.rs"
        harness.write_text('''#[test] fn test_pass_case() {}
#[test] #[ignore] fn test_ignored_case() {}
#[test] fn test_fail_case() { panic!("deliberate process failure"); }
''')
        program = cls.root / "program.rs"
        program.write_text('''fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("stderr") => eprintln!("diagnostic without stdout"),
        Some("whitespace") => print!(" \\n\\t"),
        Some("exit23") => std::process::exit(23),
        _ => println!("downstream value: 17"),
    }
}
''')
        rustc = os.environ.get("RUSTC", "rustc")
        for source, target, args in [
            (harness, "harness", ["--test"]), (program, "program", []),
            (validator, "validator", ["--test"]),
        ]:
            subprocess.run([rustc, *args, str(source), "-o", str(cls.root / target)], check=True,
                           capture_output=True, text=True)
        cargo = cls.root / "bin" / "cargo"
        cargo.write_text('''#!/usr/bin/env bash
set -u
case "$1" in
  clippy) exit 0 ;;
  check|bench)
    if [[ "$ADZE_GUARD_CASE" == compile_error ]]; then exit 23; fi
    exit 0 ;;
  run) exec "$ADZE_GUARD_ROOT/program" "$ADZE_GUARD_CASE" ;;
  test)
    # The new prerequisite must succeed independently before the original
    # core/doctest negative selection is dispatched below.
    for arg in "$@"; do
      if [[ "$arg" == support_tier_proof_commands ]]; then
        for validator_arg in "$@"; do
          if [[ "$validator_arg" == --list ]]; then
            exec "$ADZE_GUARD_ROOT/validator" --list
          fi
        done
        exec "$ADZE_GUARD_ROOT/validator"
      fi
    done
    case "$ADZE_GUARD_CASE" in
      zero) exec "$ADZE_GUARD_ROOT/harness" --exact absent ;;
      ignored) exec "$ADZE_GUARD_ROOT/harness" --exact test_ignored_case ;;
      ignored_doc)
        for arg in "$@"; do
          if [[ "$arg" == --doc ]]; then
            exec "$ADZE_GUARD_ROOT/harness" --exact test_ignored_case
          fi
        done ;;
      fail) exec "$ADZE_GUARD_ROOT/harness" --exact test_fail_case ;;
      exit23) exec "$ADZE_GUARD_ROOT/program" exit23 ;;
      missing_summary) exec "$ADZE_GUARD_ROOT/program" stdout ;;
      mixed)
        "$ADZE_GUARD_ROOT/harness" --exact test_pass_case &&
          exec "$ADZE_GUARD_ROOT/harness" --exact absent ;;
      aggregate_fail)
        "$ADZE_GUARD_ROOT/harness" --exact test_pass_case || exit "$?"
        exec "$ADZE_GUARD_ROOT/harness" --exact test_fail_case ;;
      masked_aggregate_fail)
        "$ADZE_GUARD_ROOT/harness" --exact test_pass_case || exit "$?"
        "$ADZE_GUARD_ROOT/harness" --exact test_fail_case
        exit 0 ;;
    esac
    exec "$ADZE_GUARD_ROOT/harness" --exact test_pass_case ;;
  *) exit 99 ;;
esac
''')
        cargo.chmod(0o755)

    @classmethod
    def tearDownClass(cls) -> None:
        cls.temp.cleanup()

    def run_script(self, script: str, selection: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["bash", str(self.root / "scripts" / script)], cwd=self.root,
            env={**os.environ, "PATH": str(self.root / "bin") + os.pathsep + os.environ["PATH"],
                 "ADZE_GUARD_ROOT": str(self.root), "ADZE_GUARD_CASE": selection},
            capture_output=True, text=True, timeout=30,
        )

    def test_validator_prerequisite_does_not_mask_core_zero_selection(self) -> None:
        result = self.run_script("ci-supported.sh", "zero")
        self.assertIn("15 passed; 0 failed; 0 ignored;", result.stdout)
        self.assertIn("0 passed; 0 failed; 0 ignored;", result.stdout)
        self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)

    def test_advisory_checks_behavior_and_compile_only_separately(self) -> None:
        for selection in ("zero", "ignored", "masked_aggregate_fail", "compile_error", "pass"):
            with self.subTest(selection=selection):
                result = self.run_script("ci-product.sh", selection)
                self.assertEqual(0 if selection == "pass" else 1, result.returncode,
                                 result.stdout + result.stderr)
                if selection in ("zero", "ignored"):
                    self.assertIn("refusing vacuous pass", result.stderr)

    def test_all_ignored_selection_rejected(self) -> None:
        for script in SCRIPTS:
            with self.subTest(script=script):
                result = self.run_script(script, "ignored")
                self.assertIn("0 passed; 0 failed; 1 ignored", result.stdout)
                self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)

    def test_all_ignored_doctest_selection_rejected(self) -> None:
        for script in SCRIPTS:
            with self.subTest(script=script):
                result = self.run_script(script, "ignored_doc")
                self.assertIn("1 passed; 0 failed", result.stdout)
                self.assertIn("0 passed; 0 failed; 1 ignored", result.stdout)
                self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)

    def test_zero_selection_and_missing_summary_rejected(self) -> None:
        for script in SCRIPTS:
            for selection in ("zero", "missing_summary"):
                with self.subTest(script=script, selection=selection):
                    result = self.run_script(script, selection)
                    self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)

    def test_executed_pass_and_auxiliary_zero_targets_succeed(self) -> None:
        for script in SCRIPTS:
            for selection in ("pass", "mixed"):
                with self.subTest(script=script, selection=selection):
                    result = self.run_script(script, selection)
                    self.assertEqual(0, result.returncode, result.stdout + result.stderr)
                    self.assertIn("1 passed; 0 failed", result.stdout)
                    if selection == "mixed":
                        self.assertIn("0 passed; 0 failed", result.stdout)

    def test_failed_process_and_failed_aggregate_propagate(self) -> None:
        for script in SCRIPTS:
            for selection, status in (("fail", 101), ("aggregate_fail", 101),
                                      ("masked_aggregate_fail", 1), ("exit23", 23)):
                with self.subTest(script=script, selection=selection):
                    result = self.run_script(script, selection)
                    self.assertEqual(status if script == "ci-supported.sh" else 1, result.returncode,
                                     result.stdout + result.stderr)
                    if selection in ("aggregate_fail", "masked_aggregate_fail"):
                        self.assertIn("1 passed; 0 failed", result.stdout)
                        self.assertIn("0 passed; 1 failed", result.stdout)

    def test_binary_requires_non_whitespace_stdout(self) -> None:
        for selection in ("stderr", "whitespace"):
            with self.subTest(selection=selection):
                result = self.run_script("ci-product-stable.sh", selection)
                self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)
                self.assertIn("FAIL (empty stdout)", result.stdout)
                if selection == "stderr":
                    self.assertIn("diagnostic without stdout", result.stderr)
        result = self.run_script("ci-product-stable.sh", "pass")
        self.assertEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertIn("downstream value: 17", result.stdout)


if __name__ == "__main__":
    unittest.main(verbosity=2)
