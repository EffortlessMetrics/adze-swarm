"""Offline checks of the artifact reader. No native run or success receipt is produced."""

import copy
import json
from pathlib import Path, PurePosixPath, PureWindowsPath
import runpy
import tempfile
import unittest

reader = runpy.run_path(str(Path(__file__).with_name("compare-installed-starters.py")))
encode, digest = reader["canonical"], reader["digest"]


def document():
    child = {"id": 2, "kind": "unit", "grammar_kind": "unit", "kind_id": 3, "grammar_id": 3,
             "children": [], "text": "λ", "has_alias": False, "alias_symbol_id": None}
    root = {"id": 1, "kind": "expr", "grammar_kind": "expr", "kind_id": 4, "grammar_id": 4,
            "has_alias": False, "alias_symbol_id": None,
            "children": [{"child_index": 0, "field_name": "value", "field_id": 8, "node": child}]}
    return {"diagnostics": [{"related_nodes": [2]}], "tree": {"root": root}}


class ComparisonTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)

    def grammar_stages(self, newline=b"\n"):
        original = newline.join([b"    enum Expr {", b"        #[adze::prec_left(2)]", b"    }", b""])
        edits = reader["CHECK"]["grammar_edits"](original)
        stages = dict(zip(("original", "extend", "break", "repair"), (original, *edits), strict=True))
        for name, data in stages.items():
            (self.base / f"{name}.rs").write_bytes(data)
        stderr = (b"error: failed to run custom build command for `calc v0.1.0 (/tmp/calc)`\n"
                  b"  --- stderr\n"
                  b"  Failed to build pure-Rust parser: src/grammar.rs:3:17: grammar `calc`, "
                  b"`Expr::Sub`: type `MissingOperand880` is not declared as a struct or enum "
                  b"in this grammar module. Use the exact name of a grammar struct or enum, "
                  b"or set `text` or `pattern` in a single `#[adze::leaf(...)]` to read this field from a token\n")
        return {name: digest(data) for name, data in stages.items()}, stderr

    def test_reader_binds_diagnostic_to_exact_break_position(self):
        for ending in (b"\n", b"\r\n"):
            hashes, stderr = self.grammar_stages(ending)
            stderr = stderr.replace(b"\n", ending)
            reader["check_grammar"](self.base, hashes, stderr)
            for wrong in (b"2:17", b"3:16", b"15:17"):
                with self.subTest(ending=ending, wrong=wrong), self.assertRaisesRegex(ValueError, "operand"):
                    reader["check_grammar"](self.base, hashes, stderr.replace(b"3:17", wrong))

    def test_reader_rejects_changed_stage_bytes_or_report(self):
        for name in ("extend", "break", "repair"):
            hashes, stderr = self.grammar_stages()
            path = self.base / f"{name}.rs"
            data = path.read_bytes()
            ending = b"\n" if name == "extend" else b"\r\n"
            other = b"\r\n" if name == "extend" else b"\n"
            for changed in (data.replace(ending, other), data.replace(ending, other, 1),
                            data.replace(ending, b"\r", 1), data.replace(b"Sub(", b"Add(")):
                with self.subTest(name=name, digest=digest(changed)):
                    path.write_bytes(changed)
                    with self.assertRaisesRegex(ValueError, f"{name}: wrong"):
                        reader["check_grammar"](self.base, hashes, stderr)
                    with self.assertRaisesRegex(ValueError, "hashes"):
                        reader["check_grammar"](self.base, {**hashes, name: digest(changed)}, stderr)

    def test_one_test_and_no_empty_case(self):
        expected = reader["CHECK"]["expected_tests"]
        text = (b"running 1 test\ntest a ... ok\n"
                b"test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n")
        expected(text, ["a"])
        with self.assertRaises(ValueError):
            expected(text.replace(b"1 test\n", b"1 tests\n"), ["a"])
        with self.assertRaises(ValueError):
            expected(b"running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored; "
                     b"0 measured; 0 filtered out; finished in 0.00s\n", [])

    def test_changed_stream_even_with_correct_exit(self):
        directory = self.base / "invalid"
        directory.mkdir()
        row = {"label": "invalid", "status": 1, "cwd": "/tmp/calc", "argv": ["calc", "1 + @"]}
        for key, data in (("stdout", b""), ("stderr", b"two diagnostics")):
            row[key] = digest(data)
            (directory / (key + ".bin")).write_bytes(data)
        (directory / "command.json").write_bytes(encode(row))
        check = reader["commands"]
        self.assertEqual(check(self.base, [row], ["invalid"])["invalid"], (b"", b"two diagnostics"))
        for journal in ([], [row, row], [dict(row, status=True)], [dict(row, argv=["other"])]):
            with self.subTest(journal=journal), self.assertRaises(ValueError):
                check(self.base, journal, ["invalid"])
        (directory / "stderr.bin").write_bytes(b"one diagnostic")
        with self.assertRaisesRegex(ValueError, "changed stderr"):
            check(self.base, [row], ["invalid"])

    def test_missing_and_false_exit_codes(self):
        directory = self.base / "generated"
        directory.mkdir()
        for status in (False, 0.0, "0", None, 101):
            row = {"label": "generated", "status": status}
            (directory / "command.json").write_bytes(encode(row))
            with self.subTest(status=status), self.assertRaisesRegex(ValueError, "unexpected exit"):
                reader["commands"](self.base, [row], ["generated"])

    def test_duplicate_json_keys_do_not_collapse(self):
        with self.assertRaisesRegex(ValueError, "duplicate"):
            reader["decode"](br'{"x":{"status":101,"stat\u0075s":0}}')

    def test_symbols_can_be_renumbered_without_losing_diagnostic_target(self):
        project = lambda d: reader["projection"](encode(d))
        data = document()
        baseline = project(data)
        edge = data["tree"]["root"]["children"][0]
        edge["field_id"] = 2
        edge["node"]["id"] = 9
        edge["node"]["kind_id"] = 8
        edge["node"]["grammar_id"] = 8
        data["diagnostics"][0]["related_nodes"] = [9]
        self.assertEqual(project(data), baseline)
        data["diagnostics"][0]["related_nodes"] = [1]
        self.assertNotEqual(project(data), baseline)
        data["diagnostics"][0]["related_nodes"] = [10]
        with self.assertRaisesRegex(ValueError, "target"):
            project(data)

    def test_validate_both_symbol_ids_before_renumbering(self):
        for visible, grammar in ((4, 4), (9, 3), (None, 3), (3, False), (0, False), (70000, 70000)):
            data = document()
            child = data["tree"]["root"]["children"][0]["node"]
            child["kind_id"], child["grammar_id"] = visible, grammar
            with self.subTest(visible=visible, grammar=grammar), self.assertRaisesRegex(ValueError, "symbol"):
                reader["projection"](encode(data))

    def test_generator_failure_needs_the_named_build_script_and_cause(self):
        output = (
            "error: failed to run custom build command for `edit-debug-probe v0.0.0 (/tmp/e)`\n"
            "\nCaused by:\n"
            "  process didn't exit successfully: `/tmp/build-script-build` (exit status: 101)\n"
            "  --- stdout\n  cargo::rerun-if-changed=src/lib.rs\n"
            "  --- stderr\n  Failed to build pure-Rust parser: src/lib.rs:33:29: "
            "grammar `retry_config`, `Policy`, field `backoff`: type `MissingBackoffType1138` is not declared "
            "as a struct or enum in this grammar module. Use the exact name of a grammar struct or enum, "
            "or set `text` or `pattern` in a single `#[adze::leaf(...)]` to read this field from a token\n"
        )

        def verify(text):
            reader["check_edit"]("config-edit-break", "parses_backoff", b"", text.encode())

        verify(output)
        verify(output.replace("/tmp/build-script-build", r"C:\t\build-script-build.exe")
               .replace("exit status", "exit code").replace("src/lib.rs", r"src\lib.rs").replace("\n", "\r\n"))
        for old, new in (("33:29", "0:29"), ("33:29", "33:0"), ("src/lib.rs", "src/other.rs"),
                         ("--- stdout", "--- ignored"), ("build-script-build", "unrelated"),
                         ("exit status: 101", "exit status: 0"), ("field `backoff`", "field `timeout`"),
                         ("a struct or enum", "a type")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                verify(output.replace(old, new))
        for broken in (output.replace("  --- stderr\n", "") + "  --- stderr\n",
                       output + "test unrelated ... ok\n", output + "error: secondary failure\n"):
            with self.assertRaises(ValueError):
                verify(broken)

    def test_rustc_failure_identifies_the_same_source_row(self):
        output = (
            "error[E0412]: cannot find type `MissingBackoffType1138` in this scope\n"
            "  --> src/lib.rs:33:38\n   |\n33 |    pub backoff: Option<MissingBackoffType1138>,\n"
            "error: could not compile `edit-debug-probe` (lib) due to 1 previous error\n"
        )
        verify = reader["check_edit"]
        verify("config-edit-break", "parses_backoff", b"", output.encode())
        for old, new in (("33 |", "32 |"), ("src/lib.rs", "src/other.rs"),
                         ("pub backoff", "pub delay"), ("E0412", "E0308"), ("   |", "running 1 test")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                verify("config-edit-break", "parses_backoff", b"", output.replace(old, new).encode())

    def test_repair_cannot_hide_another_test_or_error_on_stderr(self):
        stdout = (b"running 1 test\ntest repair ... ok\n"
                  b"test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.03s\n")
        reader["check_edit"]("config-edit-repair", "repair", stdout, b"    Finished\n")
        for extra in (b"  test unrelated ... ok\n", b"running 0 tests\n", b"error: build failure"):
            with self.subTest(stderr=extra), self.assertRaises(ValueError):
                reader["check_edit"]("config-edit-repair", "repair", stdout, extra)

    def test_field_order_and_shape_are_observable(self):
        project = lambda d: reader["projection"](encode(d))
        for key, value in (("field_id", False), ("field_id", None), ("field_id", 65536),
                           ("field_name", None), ("child_index", 1), ("child_index", False)):
            data = document()
            data["tree"]["root"]["children"][0][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                project(data)
        renamed = document()
        renamed["tree"]["root"]["children"][0]["field_name"] = "other"
        self.assertNotEqual(project(document()), project(renamed))

    def test_host_local_images_may_differ_but_sources_and_results_must_match(self):
        left = {"platform": "linux", "installed_cli": "native-image-a"}
        compared = ("packages", "tools", "parent_workspace", "starter_manifest", "grammar",
                    "policy_sources", "documents")
        for key in compared:
            left[key] = {key: "original"}
        right = dict(left, platform="win32", installed_cli="native-image-b")
        compare = reader["compare"]
        summary = compare({}, left, right)
        self.assertNotIn("package_first_qualified", summary)
        with self.assertRaisesRegex(ValueError, "both native hosts"):
            compare({}, left, left)
        for key in compared:
            changed = copy.deepcopy(right)
            changed[key][key] = "altered"
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, key):
                compare({}, left, changed)

    def resolutions(self, root):
        outputs = {}
        for label, project in (("dependencies", "starter λ's/calc"), ("sample-metadata", "config/sample"),
                               ("edit-metadata", "config/edit")):
            path = self.base / project
            path.mkdir(parents=True, exist_ok=True)
            (path / "Cargo.lock").write_text(
                '[[package]]\nname = "demo"\nversion = "0"\n'
                '[[package]]\nname = "adze"\nversion = "1"\nchecksum = "hash"\n'
                f'source = "{reader["CHECK"]["CRATES_IO"]}"\n', encoding="utf-8")
            manifest = root.parent / "packages/vendor/adze-1/Cargo.toml"
            data = {
                "workspace_root": str(root / project), "workspace_members": ["root"],
                "build_directory": str(root / "target"), "target_directory": str(root / "target"),
                "resolve": {"root": "root", "nodes": [
                    {"id": "root", "dependencies": ["lib"]}, {"id": "lib", "dependencies": []}]},
                "packages": [
                    {"id": "root", "manifest_path": str(root / project / "Cargo.toml"),
                     "source": None, "name": "demo", "version": "0"},
                    {"id": "lib", "manifest_path": str(manifest), "version": "1",
                     "source": reader["CHECK"]["CRATES_IO"], "name": "adze"}],
            }
            outputs[label] = (encode(data), b"")
        return outputs

    def test_unrelated_parent_or_changed_parent_is_not_a_nested_starter(self):
        parent = self.base / "starter λ's"
        parent.mkdir()
        manifest = parent / "Cargo.toml"
        original = b'[workspace]\nmembers = []\nresolver = "3"\n'
        verify = reader["parent_workspace"]
        with self.assertRaises((ValueError, OSError)):
            verify(self.base, digest(original))
        manifest.write_bytes(original)
        self.assertEqual(verify(self.base, digest(original)), digest(original))
        with self.assertRaises(ValueError):
            verify(self.base, digest(b""))
        changed = original.replace(b"[]", b'["calc"]')
        manifest.write_bytes(changed)
        for reported in (digest(original), digest(changed)):
            with self.subTest(reported=reported), self.assertRaises(ValueError):
                verify(self.base, reported)

    def test_cargo_records_use_producer_paths_and_require_the_complete_closure(self):
        for root in (PurePosixPath("/local build/check"), PureWindowsPath("D:/local build/check")):
            outputs = self.resolutions(root)

            def verify():
                reader["check_resolutions"](self.base, root, "1", {"adze": "hash", "adze-cli": "cli"}, outputs)

            verify()
            for label, (raw, stderr) in list(outputs.items()):
                for fault in ("outside", "version", "path", "empty", "disconnected", "alternate", "parent"):
                    data = json.loads(raw)
                    if fault == "outside":
                        data["packages"][1]["manifest_path"] = str(root / "Cargo.toml")
                    elif fault == "version":
                        data["packages"][1]["version"] = "0"
                    elif fault == "path":
                        data["packages"][1]["source"] = None
                    elif fault == "empty":
                        data["workspace_members"] = []
                    elif fault == "disconnected":
                        data["resolve"]["nodes"][0]["dependencies"] = []
                    elif fault == "alternate":
                        data["build_directory"] = str(root.parent / "target")
                    elif fault == "parent":
                        data["workspace_root"] = str(type(root)(data["workspace_root"]).parent)
                    outputs[label] = (encode(data), stderr)
                    with self.subTest(root=root, label=label, fault=fault), self.assertRaises(ValueError):
                        verify()
                outputs[label] = (raw, stderr)
            verify()
            lock = self.base / "config/edit/Cargo.lock"
            lock.write_bytes(lock.read_bytes().replace(b"hash", b"wrong"))
            with self.assertRaisesRegex(ValueError, "checksums"):
                verify()


if __name__ == "__main__":
    unittest.main()
