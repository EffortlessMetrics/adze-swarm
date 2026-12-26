#!/usr/bin/env python3
"""Test cookbook admission with real libtest output and changed example results."""

import contextlib
import io
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest
from unittest import mock

CB = runpy.run_path(str(Path(__file__).with_name("check-cookbook.py")))
ROOT = CB["ROOT"]


class CookbookTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="adze cookbook checks ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def check_suite(self, source):
        (self.root / "src").mkdir(exist_ok=True)
        manifest = self.root / "Cargo.toml"
        manifest.write_text('[workspace]\n[package]\nname = "recipes"\nversion = "0.0.0"\nedition = "2024"\n')
        (self.root / "src/lib.rs").write_text(source)
        suite = CB["Suite"]("standalone", "test cookbook", ["--manifest-path", str(manifest), "--lib"], ["recipe"])
        env = {**os.environ, "CARGO_NET_OFFLINE": "true", "CARGO_TARGET_DIR": str(self.root / "target"),
               "CARGO_BUILD_BUILD_DIR": str(self.root / "build")}
        subprocess.run(["cargo", "generate-lockfile", "--manifest-path", str(manifest)],
                       cwd=ROOT, env=env, check=True, timeout=60)
        return subprocess.run(CB["suite_command"](suite), cwd=ROOT, env=env,
                              capture_output=True, text=True, timeout=60)

    def test_extra_passing_test_is_fine_but_replacement_is_not(self):
        source = "#[test] fn recipe() {}\n#[test] fn extra() {}\n"
        result = self.check_suite(source)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("selected 2, passed 2, ignored 0", result.stdout)
        result = self.check_suite(source.replace("recipe", "unrelated"))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("required test did not pass: recipe", result.stderr)

    def test_expected_panic_and_ignored_tests_are_refused(self):
        for source, message in [
            ('#[test] #[should_panic] fn recipe() { panic!() }', "required test did not pass: recipe"),
            ("#[test] fn recipe() {}\n#[test] #[ignore] fn extra() {}", "expected every selected test to pass"),
        ]:
            with self.subTest(source=source):
                result = self.check_suite(source)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)

    def test_workspace_overrides_stay_separate(self):
        names = {"runtime": ".", "standalone": "examples/cookbook", "policy": "samples/config-dsl"}
        shutil.copyfile(ROOT / "rust-toolchain.toml", self.root / "rust-toolchain.toml")
        for name, folder in names.items():
            crate = self.root / folder
            (crate / "src").mkdir(parents=True)
            (crate / "src/lib.rs").touch()
            (crate / "Cargo.toml").write_text(
                f'[workspace]\n[package]\nname="{name}"\nversion="0.0.0"\nedition="2024"\n'
            )
        config = self.root / ".cargo/config.toml"
        config.parent.mkdir()
        keys = ("CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR", "CARGO_BUILD_TARGET_DIR")
        env = {k: v for k, v in os.environ.items() if k not in keys}
        resolve = CB["environment"]
        for override, settings in [
            ({}, ""),
            ({"CARGO_BUILD_TARGET_DIR": "shared target"}, ""),
            ({"CARGO_TARGET_DIR": "target", "CARGO_BUILD_BUILD_DIR": "shared build"}, ""),
            ({}, '[build]\ntarget-dir="shared target"\nbuild-dir="shared build"\n'),
            ({"CARGO_TARGET_DIR": "target"}, '[build]\nbuild-dir="shared build"\n'),
        ]:
            config.write_text(settings)
            with self.subTest(override=override, settings=settings), \
                    mock.patch.dict(os.environ, {**env, **override}, clear=True), \
                    mock.patch.dict(resolve.__globals__, ROOT=self.root):
                outputs = {name: resolve(name) for name in names}
                for key in keys[:2]:
                    paths = {Path(item[key]) for item in outputs.values()}
                    self.assertEqual(len(paths), 3)
                    self.assertEqual({p.name for p in paths}, set(names))
                    self.assertTrue(all(p.parent.name == "adze-cookbook" for p in paths))

    def test_edited_instructions_stop_before_running_anything(self):
        main = CB["main"]
        for doc, old, new in [
            ("GUIDE", "--features query", "--features other"),
            ("GUIDE", "13..17 blue", "13..18 blue"),
            ("GUIDE", "2 matches\n", "0 matches\n"),
            ("GUIDE", "cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example config\n", ""),
            ("GUIDE", "cargo run", "cargo run ; echo unchecked\ncargo run"),
            ("GUIDE", f'"{CB["INVALID"]}"', CB["INVALID"].replace(" ", r"\ ")),
            ("GUIDE", "## Proof", "~~~bash\ncargo test --no-run\n~~~\n## Proof"),
            ("GUIDE", "## Proof", "```sh\ncargo test --no-run\n```\n## Proof"),
            ("GUIDE", "## Proof", "```bash \ncargo test --no-run\n```\n## Proof"),
            ("BOOK", "--lib\n", "--lib --no-run\n"),
            ("BOOK", "host=api port=8080", "host=api port=8081"),
        ]:
            path = self.root / CB[doc].name
            path.write_text(CB[doc].read_text(encoding="utf-8").replace(old, new, 1), encoding="utf-8")
            with self.subTest(doc=doc, new=new), mock.patch.dict(main.__globals__, {doc: path}), \
                    mock.patch.object(subprocess, "run") as child:
                with self.assertRaisesRegex(ValueError, path.name):
                    main()
                child.assert_not_called()

    def test_cargo_examples_cannot_hide_in_callouts_or_indented_blocks(self):
        path = self.root / "nested.md"
        guide = CB["GUIDE"].read_text(encoding="utf-8")
        for extra in (
            "> [!TIP]\n> ```bash\n> cargo run --example unchecked\n> ```",
            "- ```bash\n  cargo test --no-run\n  ```",
            "    cargo\trun --example unchecked",
            "    $ cargo test --no-run",
        ):
            path.write_text(f"{guide}\n{extra}\n", encoding="utf-8")
            with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, path.name):
                CB["check_guide"](path, CB["SUITES"], CB["EXAMPLES"])

    def test_outputs_belong_to_their_own_commands(self):
        guide = CB["GUIDE"].read_text(encoding="utf-8")
        first, second = CB["QUERY"].stdout, CB["NO_MATCH"].stdout
        path = self.root / "swapped.md"
        path.write_text(guide.replace(first, "SWAP").replace(second, first).replace("SWAP", second),
                        encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "expected the following output"):
            CB["check_guide"](path, CB["SUITES"], CB["EXAMPLES"])

    def verify(self, example, status, out, err):
        result = subprocess.CompletedProcess([], status, out, err)
        with mock.patch.object(subprocess, "run", return_value=result) as child, \
                contextlib.redirect_stdout(io.StringIO()):
            CB["run_example"](example, {})
            self.assertEqual(child.call_args.args[0], ["cargo", "run", "--locked", *example.args])

    def test_rejected_inputs_need_the_exact_exit_stream_and_caret(self):
        for key in ("BAD_ROW", "REJECTED"):
            case = CB[key]
            self.verify(case, 1, "", case.error)
            for status, out, err in [(0, "", case.error), (101, "", case.error),
                                     (1, "success\n", case.error), (1, "", case.error.replace("^", " ^"))]:
                with self.subTest(key=key, status=status, stdout=out), self.assertRaises(ValueError):
                    self.verify(case, status, out, err)

    def test_output_drift_and_incomplete_runtime_examples_fail(self):
        for key in ("DEFAULTS", "EXPLICIT", "REPAIRED", "QUERY", "NO_MATCH", "DIAGNOSTICS", "AMBIGUITY"):
            case = CB[key]
            good = case.stdout.replace("SymbolId(N)", "SymbolId(17)")
            self.verify(case, 0, good, "")
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.verify(case, 0, good[:-1], "")
            with self.subTest(key=key, stderr=True), self.assertRaises(ValueError):
                self.verify(case, 0, good, "unexpected failure\n")

    def test_scanner_output_and_receipt_index_sections_are_required(self):
        for key in ("SCANNER", "UNTERMINATED"):
            case = CB[key]
            self.verify(case, 1 if case.error else 0, case.stdout, case.error or "")
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.verify(case, 0, case.stdout + "extra\n", "")
        case = CB["RECEIPT"]
        index = case.stdout + """
surfaces:
- parse only: parse_bench compile receipt

proof commands:
- benchmark inventory:
  command: listed command
  evidence: listed evidence

measurement plan (#869 product paths):
- parse: planned with --run (arithmetic/{small,medium,large}.expr)
- incremental_edit: deferred: not a product claim

run measured receipt:
  command: cargo run -q -p xtask -- perf-receipt --profile product-smoke --run --output <receipt.json> --runner-class <class>
  compare: append --compare <baseline.json>

non-claims:
- no stable throughput claim
- no release-blocking regression threshold
"""
        self.verify(case, 0, index, "")
        for removed in [
            "status: advisory\n",
            "\nsurfaces:\n- parse only: parse_bench compile receipt\n",
            "- parse: planned with --run (arithmetic/{small,medium,large}.expr)\n",
            "- incremental_edit: deferred: not a product claim\n",
            "  compare: append --compare <baseline.json>\n",
            "- no release-blocking regression threshold\n",
        ]:
            self.assertIn(removed, index)
            with self.subTest(removed=removed), self.assertRaises(ValueError):
                self.verify(case, 0, index.replace(removed, "", 1), "")
        # The heading and the last non-claim alone are not an index.
        with self.assertRaises(ValueError):
            self.verify(case, 0, case.stdout + "- no release-blocking regression threshold\n", "")

    def test_invalid_diagnostics_and_inconsistent_ambiguity_are_refused(self):
        for key, before, after in [
            ("DIAGNOSTICS", "generated bad input:\n", ""),
            ("DIAGNOSTICS", "λ; expected", "x; expected"),
            ("DIAGNOSTICS", "1:5 (bytes 4..6)", "1:4 (bytes 4..5)"),
            ("AMBIGUITY", '"source_file"', '"other"'),
            ("AMBIGUITY", "Number(1)", "Number(999)"),
            ("AMBIGUITY", "selected=Some(0)", "selected=Some(9)"),
            ("AMBIGUITY", "error=false", "error=true"),
            ("AMBIGUITY", "SymbolId(6)", "SymbolId(7)"),
            ("AMBIGUITY", "^^^^^^^^^^", ""),
        ]:
            case = CB[key]
            original = case.stdout.replace("SymbolId(N)", "SymbolId(6)")
            self.assertIn(before, original)
            with self.subTest(before=before), self.assertRaises(ValueError):
                self.verify(case, 0, original.replace(before, after, 1), "")


if __name__ == "__main__":
    unittest.main()
