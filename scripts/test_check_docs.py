#!/usr/bin/env python3
"""Exercise the documentation checks with a tiny offline crate and real Rustdoc."""

import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest


CHECK = Path(__file__).with_name("check-matrix-row.py").resolve()
CHECK_DOCS = CHECK.with_name("check-docs.sh")


class DocumentationTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="adze doc tests ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "src").mkdir()
        (self.root / "Cargo.toml").write_text(
            '[workspace]\n[package]\nname = "examples"\nversion = "0.0.0"\nedition = "2024"\n'
        )
        self.env = dict(os.environ, CARGO_NET_OFFLINE="true", CARGO_TARGET_DIR="target",
                        CARGO_BUILD_BUILD_DIR="target", CARGO_TERM_COLOR="never")

    def run_examples(self, second="", extra="", required=("first", "second"), shift=0):
        source = f"""
/// ```
/// assert_eq!(1 + 1, 2);
/// ```
pub fn first() {{}}

/// ```{second}
/// {"does_not_exist();" if second == "compile_fail" else "assert_eq!(2 + 2, 4);"}
/// ```
pub fn second() {{}}

/// ```{extra}
/// assert_eq!(3 + 3, 6);
/// ```
pub fn another() {{}}
"""
        (self.root / "src/lib.rs").write_text("\n" * shift + source)
        args = [arg for item in required for arg in ("--require", item)]
        return subprocess.run(
            [sys.executable, CHECK, "--no-ignored", *args, "docs", "--doc"],
            cwd=self.root, env=self.env, capture_output=True, text=True, timeout=60,
        )

    def test_runnable_items_survive_source_movement_and_new_examples(self):
        result = self.run_examples()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("selected 3, passed 3, ignored 0", result.stdout)
        result = self.run_examples(shift=17)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("first (line 19)", result.stdout)
        result = self.run_examples(required=("second", "renamed"))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("renamed", result.stderr)

    def test_compile_only_and_ignored_examples_cannot_supply_a_required_run(self):
        for mode in ("ignore", "no_run", "compile_fail"):
            with self.subTest(mode=mode):
                result = self.run_examples(second=mode)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn("second", result.stderr)
        result = self.run_examples(extra="ignore")
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("expected every selected test to pass", result.stderr)

    def test_expected_panic_does_not_prove_a_working_quickstart(self):
        (self.root / "src/lib.rs").write_text(
            '#[test] fn positive() {}\n'
            '#[test] #[should_panic] fn broken() { panic!("example failed"); }\n'
        )
        for name, status in (("positive", 0), ("broken", 1)):
            result = subprocess.run(
                [sys.executable, CHECK, "--no-ignored", "--require", name, "sample", "--lib"],
                cwd=self.root, env=self.env, capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(result.returncode, status, (result.stdout, result.stderr))
            if status:
                self.assertIn("required test did not pass: broken", result.stderr)

    def test_package_selection_includes_unit_tests_and_rustdoc(self):
        (self.root / "src/lib.rs").write_text(
            '//! ```\n//! assert_eq!(1 + 1, 2);\n//! ```\n'
            '/// ```no_run\n/// panic!("not run");\n/// ```\n'
            'pub fn example() {}\n#[test] fn unit() {}\n'
        )
        result = subprocess.run(
            [sys.executable, CHECK, "--require", "unit", "mixed", "-p", "examples"],
            cwd=self.root, env=self.env, capture_output=True, text=True, timeout=60,
        )
        self.assertEqual(result.returncode, 0, (result.stdout, result.stderr))
        self.assertIn("selected 3, passed 3, ignored 0", result.stdout)

    def test_only_a_complete_rustdoc_footer_may_follow_a_complete_inventory(self):
        inventory = runpy.run_path(str(CHECK))["inventory"]
        listed = ["src/lib.rs - first (line 3): test", "1 test, 0 benchmarks"]
        footer = "all doctests ran in 0.18s; merged doctests compilation took 0.16s"
        self.assertEqual(inventory([*listed, footer]), [{"src/lib.rs - first (line 3)"}])
        with self.assertRaises(ValueError):
            inventory(["ordinary: test", "1 test, 0 benchmarks", footer])
        for rows in ([footer], [listed[0], footer], [footer, *listed],
                     [*listed, footer, footer], [*listed, footer[:-1]]):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                inventory(rows)

    @unittest.skipUnless(os.name == "posix", "requires a Bash command on PATH")
    def test_documentation_failure_stops_before_the_examples(self):
        cargo = self.root / "cargo"
        cargo.write_text(
            '#!/usr/bin/env bash\n'
            '[[ "$RUSTDOCFLAGS" == "-D warnings" && -z "${CARGO_ENCODED_RUSTDOCFLAGS+x}" ]] || exit 91\n'
            '[[ "$*" == "doc --locked --workspace --no-deps --features strict_docs" ]] || exit 92\n'
            'exit 23\n'
        )
        cargo.chmod(0o755)
        result = subprocess.run(
            ["bash", CHECK_DOCS], cwd=self.root, capture_output=True, text=True, timeout=20,
            env=dict(self.env, PATH=str(self.root) + os.pathsep + os.environ["PATH"],
                     RUSTDOCFLAGS="-Awarnings", CARGO_ENCODED_RUSTDOCFLAGS="-Awarnings"),
        )
        self.assertEqual(result.returncode, 23, result.stderr)


if __name__ == "__main__":
    unittest.main()
