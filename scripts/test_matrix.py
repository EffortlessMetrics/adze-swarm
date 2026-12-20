#!/usr/bin/env python3
"""Exercise the manual matrix with a real libtest harness and a tiny Cargo stand-in.

Run on a POSIX host with python3 scripts/test_matrix.py. The stand-in
records every selector, skips formatting and Clippy, and injects failures into
specific lists or runs. This fixture never builds the workspace.
"""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


MATRIX = Path(__file__).with_name("test-matrix.sh").resolve()
SNAPSHOT = "snapshot_glr_forest_ambiguous_alternatives"
ROWS = [
    "-p adze-glr-core",
    "-p adze-glr-core --features strict-invariants",
    "-p adze --lib",
    "-p adze --tests",
    "-p adze --features pure-rust,query,with-grammars,serialization,ts-compat --test parse_tree_snapshots",
    "-p adze-tablegen",
    "-p adze-ir",
    "-p adze-tool",
    "-p adze-macro",
    "--manifest-path tools/ts-bridge/Cargo.toml --features ts-ffi-raw",
    "-p adze --features runtime-e2e",
]

CARGO = r"""#!/usr/bin/env bash
set -euo pipefail
case "$1" in
    fmt|clippy) exit 0 ;;
    test) shift ;;
    *) exit 90 ;;
esac
if [[ "$*" == *tools/ts-bridge/* ]]; then
    [[ "$CARGO_TARGET_DIR" == "$BASE_TARGET/ts-bridge" ]] || exit 91
else
    [[ "$CARGO_TARGET_DIR" == "$BASE_TARGET" ]] || exit 92
fi
echo "$*" >> calls
mode=run
if [[ "$*" == *" -- --list" ]]; then mode=list; fi
fixture=positive
if [[ "$*" == "$ROW" || "$*" == "$ROW -- --list" ]]; then fixture=$FAULT; fi
args=()
if [[ $mode == list ]]; then args+=(--list); fi
case "$mode:$fixture" in
    list:empty) exec ./empty --list ;;
    list:warning)
        echo "warning: unused import parser::unused" >&2
        echo "diagnostics::not_a_test: test" >&2
        exec ./harness --list --exact absent ;;
    run:zero) exec ./harness --exact absent ;;
    *:ignored) exec ./ignored "${args[@]}" ;;
    *:filtered) exec ./harness "${args[@]}" --exact snapshot_glr_forest_ambiguous_alternatives ;;
    run:renamed) ./harness | sed 's/top_level/substitute/g' ;;
    run:duplicate) ./harness | sed 's/top_level/qualified::passes/g' ;;
    list:missing-list) ./harness --list | sed '/tests, /d' ;;
    run:missing-run) ./harness | sed '/^test result:/d' ;;
    run:truncated) ./harness | sed 's/; finished in.*//' ;;
    run:extra) ./harness; ./empty ;;
    run:failed) ./harness | sed 's/test result: ok/test result: FAILED/' ;;
    run:cancelled-run|list:cancelled-list) ./harness "${args[@]}"; kill -TERM $$ ;;
    run:nonzero-run|list:nonzero-list) ./harness "${args[@]}"; exit 23 ;;
    *:no_snapshot) ./harness "${args[@]}" | sed 's/snapshot_glr_forest_ambiguous_alternatives/other_test/g' ;;
    *:ignored_snapshot) exec ./ignored_snapshot "${args[@]}" ;;
    *)
        # Legitimate package-wide selections include empty targets and names
        # that repeat in *different* executables.
        if [[ "$*" == *parse_tree_snapshots* && "$fixture" == positive ]]; then
            exec ./snapshot "${args[@]}"
        elif [[ "$*" != *parse_tree_snapshots* ]]; then
            ./empty "${args[@]}"
            ./harness "${args[@]}"
        fi
        exec ./harness "${args[@]}" ;;
esac
"""


class MatrixTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix":
            raise RuntimeError("the fake Cargo process requires a POSIX shell and signals")
        temp = tempfile.TemporaryDirectory(prefix="adze-matrix-")
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        (cls.root / "cargo").write_text(CARGO)
        (cls.root / "cargo").chmod(0o755)
        (cls.root / "empty.rs").write_text("")
        (cls.root / "snapshot.rs").write_text(f"#[test] fn {SNAPSHOT}() {{}}")
        (cls.root / "ignored.rs").write_text("#[test] #[ignore] fn skipped() {}")
        (cls.root / "harness.rs").write_text(
            f"#[test] #[cfg_attr(skip, ignore)] fn {SNAPSHOT}() {{}}\n"
            "#[test] fn top_level() {}\n"
            'mod qualified { #[test] #[should_panic] fn passes() { panic!("expected"); } }\n'
            '#[test] #[ignore = "deliberate"] fn skipped() {}\n'
        )
        for binary, source, flags in [
            ("harness", "harness.rs", []),
            ("ignored_snapshot", "harness.rs", ["--cfg", "skip"]),
            ("empty", "empty.rs", []),
            ("snapshot", "snapshot.rs", []),
            ("ignored", "ignored.rs", []),
        ]:
            subprocess.run(
                [os.environ.get("RUSTC", "rustc"), "--test", source, *flags, "-o", binary],
                cwd=cls.root, check=True,
            )

    def run_matrix(self, fault="positive", row=4, optional=False):
        calls = self.root / "calls"
        calls.write_text("")
        target = str(self.root / "build directory")
        result = subprocess.run(
            ["bash", MATRIX], cwd=self.root, capture_output=True, text=True, timeout=30,
            env=dict(os.environ, PATH=str(self.root) + os.pathsep + os.environ["PATH"],
                     BASE_TARGET=target, CARGO_TARGET_DIR=target,
                     ROW=ROWS[row], FAULT=fault, TS_BRIDGE_TESTS=str(int(optional)),
                     RUNTIME_E2E=str(int(optional)), RUST_TEST_THREADS="1"),
        )
        self.output = result.stdout + result.stderr
        self.calls = calls.read_text().splitlines()
        return result.returncode

    def test_selectors_and_mixed_targets(self):
        for optional in [False, True]:
            with self.subTest(optional=optional):
                self.assertEqual(self.run_matrix(optional=optional), 0, self.output)
                rows = ROWS if optional else ROWS[:-2]
                self.assertEqual(self.calls, [cmd for row in rows for cmd in (row + " -- --list", row)])
                self.assertIn("selected 8, passed 6, ignored 2", self.output)
                self.assertIn("selected 1, passed 1, ignored 0", self.output)
                self.assertIn(f"test {SNAPSHOT} ... ok", self.output)

    def test_malformed_or_incomplete_evidence_fails(self):
        cases = {
            "empty": "no tests discovered",
            "warning": "no tests discovered",
            "zero": "running 0 tests but discovered 4",
            "ignored": "no passing tests executed",
            "filtered": "3 filtered out",
            "renamed": "unexpected or repeated test result",
            "duplicate": "unexpected or repeated test result",
            "missing-list": "incomplete libtest inventory",
            "missing-run": "completed 0 of 1 harnesses",
            "truncated": "unexpected libtest output",
            "failed": "unexpected libtest output",
            "extra": "missing summary or extra harness",
            "no_snapshot": f"required test did not pass: {SNAPSHOT}",
            "ignored_snapshot": f"required test did not pass: {SNAPSHOT}",
        }
        for fault, reason in cases.items():
            with self.subTest(fault=fault):
                self.assertEqual(self.run_matrix(fault), 1, self.output)
                self.assertIn(reason, self.output)
                self.assertNotIn("All checks passed", self.output)
                self.assertIn("runtime (extended grammar snapshots)", self.output)

    def test_each_runtime_selection_must_run(self):
        for row in [2, 3]:
            with self.subTest(row=row):
                self.assertNotEqual(self.run_matrix("zero", row), 0, self.output)

    def test_cargo_failure_and_cancellation_win_over_valid_output(self):
        for fault, expected in [("nonzero", 23), ("cancelled", 143)]:
            for phase in ["list", "run"]:
                with self.subTest(fault=fault, phase=phase):
                    self.assertEqual(self.run_matrix(f"{fault}-{phase}", 0), expected, self.output)
                    self.assertNotIn("All checks passed", self.output)


if __name__ == "__main__":
    unittest.main()
