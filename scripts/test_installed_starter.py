"""Fast refusal controls for the local starter rehearsal. No build or install."""

import hashlib
import json
import runpy
import tempfile
import unittest
from pathlib import Path

proof = runpy.run_path(str(Path(__file__).with_name("check-installed-starter.py")))


class StarterTests(unittest.TestCase):
    def test_grammar_edits_exercise_both_file_endings(self):
        lf = b'pub enum Expr {\n        #[adze::prec_left(2)]\n        Product,\n}\n'
        for original in (lf, lf.replace(b"\n", b"\r\n")):
            with self.subTest(original=original):
                extend, broken, repair = proof["grammar_edits"](original)
                self.assertIn(b'\n', extend)
                self.assertNotIn(b'\r', extend)
                self.assertIn(b'text = "-"', extend)
                for data in (broken, repair):
                    self.assertIn(b"\r\n", data)
                    body = data.replace(b"\r\n", b"")
                    self.assertNotIn(b"\r", body)
                    self.assertNotIn(b"\n", body)
                self.assertIn(b'Box<MissingOperand880>', broken)
                self.assertIn(b'pattern = "[-~]"', repair)
                self.assertNotIn(b'MissingOperand880', repair)

    def test_cr_only_does_not_count_as_a_line_ending(self):
        with self.assertRaisesRegex(ValueError, "line ending"):
            proof["grammar_edits"](b'one\r        #[adze::prec_left(2)]\r')

    def test_starter_manifest_binds_package_features_and_all_dependencies(self):
        check = proof["starter_manifest"]
        original = b'''[package]
name = "calc"
version = "0.1.0"
edition = "2024"
[dependencies]
adze = { version = "0.10.0" }
[build-dependencies]
adze-tool = { version = "0.10.0" }
[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
[workspace]
'''
        digest = check(original, "0.10.0")
        self.assertEqual(digest, hashlib.sha256(original).hexdigest())
        self.assertNotEqual(digest, check(original + b"\n", "0.10.0"))
        with self.assertRaisesRegex(ValueError, "calc manifest"):
            check(original, "0.10.1")
        for changed in (
            original[original.index(b"[dependencies]"):],
            original.replace(b'"calc"', b'"other"'),
            original.replace(b'0.1.0', b'0.1.1'),
            original.replace(b'2024', b'2021'),
            original.replace(b'default = ["pure-rust"]', b'default = []'),
            original.replace(b'[dependencies]', b'[dependencies]\nextra = "1"'),
            original.replace(b'[build-dependencies]', b'[build-dependencies]\nother = "1"'),
            original + b'[patch.crates-io]\nadze = { path = "../local" }\n',
            original + b'[target.\'cfg(unix)\'.dependencies]\nother = "1"\n',
        ):
            self.assertNotEqual(original, changed)
            with self.subTest(changed=changed), self.assertRaisesRegex(ValueError, "calc manifest"):
                check(changed, "0.10.0")

    def test_calc_resolution_must_match_the_child_manifest(self):
        def dep(name, kind):
            return {"name": name, "kind": kind, "req": "^0.10.0",
                    "features": [], "uses_default_features": True, "source": proof["CRATES_IO"],
                    "optional": False, "rename": None, "target": None, "registry": None}

        runtime = dep("adze", None)
        tool = dep("adze-tool", "build")
        package = {"id": "calc", "name": "calc", "version": "0.1.0", "edition": "2024",
                   "features": {"default": ["pure-rust"], "pure-rust": ["adze/pure-rust"]},
                   "dependencies": [tool, runtime]}

        def verify(**updates):
            metadata = {"resolve": {"root": "calc"}, "packages": [dict(package, **updates)]}
            proof["check_starter_metadata"](metadata, "0.10.0")

        verify()
        for updates in ({"name": "different"}, {"id": "different"}, {"features": {}},
                        {"version": "0.1.1"}, {"edition": "2021"}, {"dependencies": [tool]}):
            with self.subTest(updates=updates), self.assertRaises(ValueError):
                verify(**updates)
        for key, value in (("kind", "build"), ("req", "^0.9"), ("target", "cfg(unix)"),
                           ("source", None), ("path", "/wrong"), ("optional", True),
                           ("features", ["glr"]), ("uses_default_features", False),
                           ("rename", "other"), ("registry", "other")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                verify(dependencies=[tool, dict(runtime, **{key: value})])

    def test_upload_retains_both_manifests_and_the_child_lock(self):
        name = proof["STARTER_PARENT"]
        self.assertEqual(name, "starter λ's")
        workflow = Path(__file__).resolve().parents[1] / ".github/workflows/local-release-receipt.yml"
        paths = [line.strip() for line in workflow.read_text("utf-8").splitlines()]
        for suffix in ("Cargo.toml", "calc/Cargo.toml", "calc/Cargo.lock"):
            path = "${{ steps.starter.outputs.parent }}/check/" + name + "/" + suffix
            self.assertEqual(paths.count(path), 1, path)

    def test_outer_workspace_survives_each_command(self):
        with tempfile.TemporaryDirectory() as temp:
            outer = Path(temp) / "starter λ's"
            outer.mkdir()
            workspace = outer / "Cargo.toml"
            original = b'[workspace]\nmembers = []\nresolver = "3"\n'
            workspace.write_bytes(original)
            verify = proof["check_parent"]
            verify(outer)
            (outer / "calc").mkdir()
            verify(outer)
            workspace.write_bytes(original + b"# edited\n")
            with self.assertRaisesRegex(ValueError, "parent workspace"):
                verify(outer)
            workspace.write_bytes(original)
            for extra in ("Cargo.lock", "target"):
                with self.subTest(extra=extra):
                    changed = outer / extra
                    changed.touch()
                    with self.assertRaisesRegex(ValueError, "parent workspace"):
                        verify(outer)
                    changed.unlink()
            verify(outer)

    def test_installed_cli_checks_the_repaired_token_and_both_diagnostics(self):
        def point(column):
            return {"row": 0, "column": column}

        def node(kind, start, end, *children, text=None, error=False):
            return {
                "kind": kind, "grammar_kind": kind, "text": text,
                "children": [{"node": child} for child in children],
                "range": {"start_byte": start, "end_byte": end,
                          "start_point": point(start), "end_point": point(end)},
                "flags": {"extra": text == " ", "terminal": text is not None, "missing": False,
                          "error": error, "has_error": error or any(c["flags"]["has_error"] for c in children)},
            }

        def number(start, digit):
            return node("Expr", start, start + 1, node(r"/\d+/", start, start + 1, text=digit))

        def check(source):
            proof["expected_cli_document"](source, json.dumps(document).encode())

        op = node("_/[-~]/", 2, 3, text="~")
        sub = node("Expr_Sub", 0, 5, number(0, "9"), node(r"_/\s+/", 1, 2, text=" "),
                   op, node(r"_/\s+/", 3, 4, text=" "), number(4, "2"))
        root = node("source_file", 0, 5, node("Expr", 0, 5, sub))
        document = {"schema": "adze.document.v1", "language": {"name": "calc"},
                    "source": {"byte_len": 5}, "metadata": {"outcome": "complete", "error_count": 0},
                    "diagnostics": [], "tree": {"root": root}}
        check("9 ~ 2")
        with self.assertRaises(ValueError):
            proof["expected_cli_document"]("9 ~ 2", json.dumps(document).encode(), before_alias=True)
        for obj, key, wrong in [
            (document, "schema", "adze.tree.v1"), (document, "tree", {}),
            (document, "language", {"name": "other"}), (document["source"], "byte_len", 0),
            (document, "diagnostics", {}), (op, "grammar_kind", '"-"'), (op, "kind", '"-"'),
            (op["range"], "start_byte", 0), (op["flags"], "error", True),
            (op["flags"], "missing", True), (op, "text", "-"), (sub, "kind", "Expr_Add"),
        ]:
            original, obj[key] = obj[key], wrong
            with self.subTest(key=key), self.assertRaises(ValueError):
                check("9 ~ 2")
            obj[key] = original

        def diagnostic(found, start):
            return {"found": found, "expected": ["number"], "start_byte": start, "end_byte": 5,
                    "point_range": {"start": point(start), "end": point(5)},
                    "message": f"{found}; expected one of: number", "related_nodes": [1]}

        first, last = diagnostic("@", 4), diagnostic("end of input", 5)
        document["metadata"] = {"outcome": "failed", "error_count": 2}
        document["diagnostics"] = [first, last]
        root["flags"]["has_error"] = True
        with self.assertRaises(ValueError):
            check("1 + @")  # Same length and error flag, but still the old subtraction tree.
        bad = node("end", 4, 5, text="@", error=True)
        bad["id"] = 1
        document["tree"]["root"] = node("source_file", 0, 5, bad)
        check("1 + @")
        for errors in [
            [first], [last, first], [first, first], [first, last, last],
            [{**first, "start_byte": 3}, last], [first, {**last, "expected": []}],
            [first, {**last, "message": ""}], [first, {**last, "related_nodes": []}],
            [{**first, "point_range": last["point_range"]}, last],
        ]:
            with self.subTest(errors=errors), self.assertRaises(ValueError):
                document["diagnostics"] = errors
                check("1 + @")

    def test_only_three_exact_generated_passes_count(self):
        tests = proof["GENERATED"]
        lines = ["running 3 tests", *(f"test {name} ... ok" for name in reversed(tests)),
                 "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"]
        data = "\r\n".join(lines)
        proof["expected_tests"](data.encode(), tests)
        for wrong in [
            data.replace(lines[2], lines[1]),
            data.replace("0 ignored", "1 ignored"),
            data.replace("0 filtered", "1 filtered"),
            data.replace(lines[2], ""),
            data + "\n" + data,
            data.replace(lines[-1], ""),
        ]:
            with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                proof["expected_tests"](wrong.encode(), tests)

    def test_invalid_parse_cannot_emit_a_value_or_point_at_the_wrong_token(self):
        parse = proof["expected_parse"]
        error = (
            b'unexpected token "@", expected one of: number at 1:5 (bytes 4..5)\r\n1 + @\r\n    ^\r\n'
            b'unexpected end of input, expected one of: number at 1:6 (bytes 5..5)\r\n1 + @\r\n     ^\r\n'
        )
        parse("1 + @", b"", error, None)
        for stdout, stderr in [
            (b"Number(1)", error),
            (b"", error.replace(b"4..5", b"0..1")),
            (b"", error.replace(b"@", b"~", 1)),
            (b"", error.replace(b"    ^", b"^")),
            (b"", b"cargo failed"),
            (b"", error.split(b"unexpected end")[0]),
            (b"", error + b"unrelated failure\n"),
            (b"", error.replace(b"5..5", b"5..6")),
            (b"", error.replace(b"number", b"other")),

        ]:
            with self.subTest(stderr=stderr), self.assertRaises(ValueError):
                parse("1 + @", stdout, stderr, None)
        with self.assertRaises(ValueError):
            parse("9 ~ 2", proof["PRECEDENCE"], b"", proof["SUBTRACTION"])

    def test_rejected_operators_require_both_exact_diagnostics(self):
        parse = proof["expected_parse"]
        for symbol, expected in [("-", '"*", "+", end'), ("~", '"*", "+", "-", end')]:
            source = f"9 {symbol} 2"
            first = f'unexpected token "{symbol}", expected one of: {expected} at 1:3 (bytes 2..3)\n{source}\n  ^\n'
            second = f'unexpected token "2", expected one of: {expected} at 1:5 (bytes 4..5)\n{source}\n    ^\n'
            output = (first + second).encode()
            parse(source, b"", output, None)
            parse(source, b"", output.replace(b"\n", b"\r\n"), None)
            for wrong in [
                first.encode(), output + b"unrelated error\n",
                output.replace(b"4..5", b"5..6"), output.replace(b"    ^", b"  ^"),
                output.replace(b'"2"', b'"3"'), output.replace(b"end", b"other"),
                output.rstrip(b"\n"),
            ]:
                with self.subTest(source=source, wrong=wrong), self.assertRaises(ValueError):
                    parse(source, b"", wrong, None)

    def test_unrelated_build_errors_do_not_count_as_the_expected_break(self):
        header = "error: failed to run custom build command for `calc v0.1.0 (/tmp/calc)`"
        cause = (
            "  --- stderr\n"
            "  Failed to build pure-Rust parser: src/grammar.rs:15:17: grammar `calc`, "
            "`Expr::Sub`: type `MissingOperand880` is not declared as a struct or enum in this grammar module. "
            "Use the exact name of a grammar struct or enum, "
            "or set `text` or `pattern` in a single `#[adze::leaf(...)]` to read this field from a token"
        )
        broken = b"\r\n" * 14 + b"        Sub(Box<MissingOperand880>, more),\r\n"

        def check(stderr):
            proof["expected_break"](stderr, broken)

        for malformed in (b"", broken + broken, b"\r\n" + broken, broken.replace(b"Sub", b"Sub ")):
            with self.subTest(malformed=malformed), self.assertRaises(ValueError):
                proof["expected_break"](f"{header}\n{cause}\n".encode(), malformed)
        check(f"{header}\n{cause}\n".encode())
        windows = cause.replace("src/grammar.rs", r"src\grammar.rs")
        check(f"{header}\n{windows}\n".replace("\n", "\r\n").encode())
        for path in [
            "src/grammar.rs:14:17", "src/grammar.rs:15:18",
            "src/grammar.rs:0:17", "src/grammar.rs:15:0", r"src\other.rs:15:17",
            r"src\\grammar.rs:15:17", "src//grammar.rs:15:17", "src/grammar.rs:15",
            "other/src/grammar.rs:15:17", "src/grammarXrs:15:17",
        ]:
            wrong = cause.replace("src/grammar.rs:15:17", path)
            with self.subTest(path=path), self.assertRaises(ValueError):
                check(f"{header}\n{wrong}\n".encode())
        for wrong in [
            f"error: failed to download adze\n{cause}",
            f"{header}\n{cause}\nerror: unrelated failure",
            f"{header}\n{cause.replace('Expr::Sub', 'Expr::Add')}",
            f"{header}\n{cause.replace('  --- stderr', '  --- stdout')}",
            f"{header}\n{cause.replace('src/grammar.rs:15:17', 'src/lib.rs')}",
            f"{header}\n{cause.replace('is not declared as a struct or enum in this grammar module', 'unrelated')}",
            f"{header}\n{cause.replace('MissingOperand880', 'OtherType')}",
        ]:
            with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                check(wrong.encode())

    def test_lock_requires_the_selected_package_directory_and_checksum(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            vendor = root / "vendor"
            runtime = vendor / "adze-0.10.0"
            runtime.mkdir(parents=True)
            for folder in [root, runtime]:
                (folder / "Cargo.toml").touch()
            lock = root / "Cargo.lock"
            lock.write_text(f'[[package]]\nname="adze"\nsource="{proof["CRATES_IO"]}"\nchecksum="original"\n', encoding="utf-8")
            selected = {"adze": (runtime, "original"), "adze-cli": (None, None)}
            dep = {"name": "adze", "id": "runtime", "source": proof["CRATES_IO"],
                   "manifest_path": str(runtime / "Cargo.toml")}
            metadata = {"resolve": {"root": "project"}, "workspace_members": ["project"],
                        "workspace_root": str(root),
                        "packages": [{"id": "project", "source": None,
                                      "manifest_path": str(root / "Cargo.toml")}, dep]}
            check = proof["check_lock"]
            check(root, metadata, vendor, selected)
            with self.assertRaisesRegex(ValueError, "workspace root"):
                check(root, {**metadata, "workspace_root": str(root.parent)}, vendor, selected)
            for changed in [
                {**dep, "source": None},
                {**dep, "source": "registry+unexpected"},
                {**dep, "manifest_path": str(root / "Cargo.toml")},
                {**dep, "name": "unrelated"},
            ]:
                metadata["packages"][1] = changed
                with self.subTest(changed=changed), self.assertRaises(ValueError):
                    check(root, metadata, vendor, selected)
            metadata["packages"][1] = dep
            with self.assertRaises(ValueError):
                check(root, {**metadata, "packages": [dep]}, vendor, selected)
            with self.assertRaises(ValueError):
                check(root, {**metadata, "packages": [*metadata["packages"], dep]}, vendor, selected)
            selected["adze"] = (runtime, "changed")
            with self.assertRaises(ValueError):
                check(root, metadata, vendor, selected)

    def test_original_archives_must_match_the_selected_release_inventory(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            evidence = base / "adze-release-evidence"
            candidate, tree = "a" * 40, "b" * 40
            version, name = "0.10.0", "adze-cli"
            key = f"{name}-{version}"

            def file(path, data):
                target = evidence / path
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(data)
                return {"path": path, "bytes": len(data), "sha256": proof["fingerprint"](target)}

            archive = file(f"original/{key}.crate", b"mock .crate")
            members = file(f"metadata/{key}/original-files.json", b'{"lib.rs": {"sha256": "abc"}}')
            row = {"name": name, "version": version, "original": archive, "original_members": members}
            data = {"selected_version": version, "ordered_crates": [name], "archives": [row],
                    "stage": "qualification", "harness_status": "completed_qualified",
                    "archive_preparation_complete": True, "error": None,
                    "source": {"commit": candidate, "tree": tree}, "package_first_qualified": True}

            def select():
                file("archive-provenance.json", json.dumps(data).encode())
                return proof["original_packages"](base, candidate, tree, version, [name])

            expected = {"package": archive["sha256"], "files": {"lib.rs": "abc"}}
            self.assertEqual(expected, select()[name][1])
            for obj, field, wrong in [
                (data["source"], "tree", candidate), (data, "selected_version", "other"),
                (data, "archives", [row, row]), (data, "ordered_crates", []),
                (data, "harness_status", "completed_unqualified"),
                (data, "package_first_qualified", 1), (row, "version", "9.0.0"),
                (members, "path", "metadata/other.json"), (members, "sha256", "f" * 64),
                (archive, "bytes", 1), (archive, "sha256", "f" * 64),
            ]:
                previous, obj[field] = obj[field], wrong
                with self.subTest(field=field), self.assertRaises(ValueError):
                    select()
                obj[field] = previous
            (evidence / archive["path"]).write_bytes(b"swap .crate")
            with self.assertRaises(ValueError):
                select()

    def test_only_the_matching_local_registry_image_is_reused(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            evidence = base / "adze-release-evidence"
            install = evidence / "install"
            install.mkdir(parents=True)
            (evidence / "install-lock").mkdir()
            candidate, tree = "a" * 40, "b" * 40
            target, version = "x86_64-unknown-linux-gnu", "0.10.0"
            data = b"fixture only, never executed"
            digest = hashlib.sha256(data).hexdigest()
            image = install / "compiler-image.bin"
            served = {"adze-tool": "c" * 64, "adze-cli": "d" * 64, "adze": "e" * 64}
            source = {"source_commit": candidate, "source_tree": tree, "selected_version": version}
            checks = [{"id": name, "derived": True} for name in (
                "clean_source_and_release_graph", "original_and_served_archives",
                "locked_dependency_resolution", "journaled_cargo_install",
                "compiler_image_matches_installed", "installed_cli_and_starter_execution",
                "aggregate_receipt_derived",
            )]
            qualification = {"kind": "local-release-qualification", "selected_version": version,
                             "package_first_qualified": True, "predicates": checks}
            report = {"source_commit": candidate, "version": version, "target": target,
                      "crates": [{"name": k, "version": version, "checksum": v} for k, v in served.items()],
                      "package_first_qualified": True, "qualification": qualification}
            registry = "sparse+http://127.0.0.1:1234/verified/index/"
            lock = {"source": source, "root": "adze-cli", "version": version, "registry": registry,
                    "external_root_archive_sha256": served["adze-cli"],
                    "dependency_checksums": {"adze-tool": served["adze-tool"]},
                    "locked_metadata_sha256": "f" * 64}
            build = {
                "source": source, "tracking": {"target": target},
                "installed_package": f"adze-cli {version} ({registry})",
                "verified_package_archives": {k: served[k] for k in ("adze-cli", "adze-tool")},
                "locked_metadata_sha256": lock["locked_metadata_sha256"],
                "installed": {"size_bytes": len(data), "sha256": digest},
                "retained": {"bytes": len(data), "sha256": digest, "path": "install/compiler-image.bin"},
            }
            observation = {"observed_image": build["installed"], "matched_after_init_exit_zero": True,
                           "requested_package": "adze-cli", "requested_version": version}
            inventory = {
                "archives": [{"name": k, "version": version, "served": {"sha256": v}}
                             for k, v in served.items()],
                "installed_image_observation": observation, "qualification": qualification,
                "source": {"commit": candidate, "tree": tree, "clean_tracked_and_untracked": True},
                "verified_install_index": registry,
                "package_first_qualified": True, "harness_status": "completed_qualified",
                "stage": "qualification", "archive_preparation_complete": True, "error": None,
            }

            def read():
                return proof["retained_cli"](base, candidate, tree, version, target)

            def write_record(name, value):
                raw = json.dumps(value).encode()
                (evidence / name).write_bytes(raw)
                return {"path": name, "bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest()}

            def write():
                image.write_bytes(data)
                raw = json.dumps(report).encode()
                (base / "receipt.json").write_bytes(raw)
                (evidence / "journey-observations.json").write_bytes(raw)
                (evidence / "qualification.json").write_text(json.dumps(qualification), "utf-8")
                inventory["install_lock_artifacts"] = [write_record("install-lock/verified.json", lock)]
                inventory["install_build_artifacts"] = [
                    build["retained"], write_record("install/verified-build.json", build),
                ]
                write_record("archive-provenance.json", inventory)

            write()
            self.assertEqual(data, read()[0])
            # Update adjacent checksums too, so mismatches reach the cross-file checks.
            for obj, key, wrong in [
                (report, "source_commit", "c" * 40), (report, "target", "x86_64-pc-windows-msvc"),
                (report["crates"][0], "checksum", "f" * 64),
                (report, "version", "9.0.0"), (report, "package_first_qualified", False),
                (report, "qualification", {**qualification, "package_first_qualified": False}),
                (inventory, "harness_status", "completed_unqualified"), (inventory, "error", "failed"),
                (inventory, "qualification", {}), (qualification, "package_first_qualified", False),
                (qualification, "predicates", checks[:-1]), (qualification, "predicates", checks + checks[:1]),
                (checks[0], "derived", False), (checks[-1], "id", "unknown"),
                (observation, "matched_after_init_exit_zero", False),
                (build["tracking"], "target", "x86_64-pc-windows-msvc"),
                (build["verified_package_archives"], "adze-cli", "f" * 64),
                (build, "verified_package_archives", {"adze-cli": served["adze-cli"]}),
                (inventory["source"], "clean_tracked_and_untracked", False),
                (inventory["source"], "commit", "f" * 40), (inventory["source"], "tree", "e" * 40),
                (inventory, "verified_install_index", "another-index"),
                (build, "installed_package", f"adze-cli 0.9.0 ({registry})"),
                (build, "installed_package", f"adze-cli {version} (another-index)"),
                (lock, "registry", "another-index"),
                (lock, "locked_metadata_sha256", "0" * 64),
                (lock, "dependency_checksums", {}), (lock, "root", "adze-tool"),
                (build["source"], "source_tree", "c" * 40), (build["installed"], "sha256", "f" * 64),
                (build["retained"], "bytes", 1), (build["retained"], "path", "other.bin"),
            ]:
                previous, obj[key] = obj[key], wrong
                write()
                with self.subTest(key=key), self.assertRaises(ValueError):
                    read()
                obj[key] = previous
            for file in [base / "receipt.json", evidence / "qualification.json"]:
                write()
                file.write_bytes(b"{}")
                with self.subTest(file=file), self.assertRaises(ValueError):
                    read()
            for path in ("install-lock/verified.json", "install/verified-build.json"):
                write()
                with (evidence / path).open("ab") as record:
                    record.write(b" ")
                with self.subTest(changed=path), self.assertRaises(ValueError):
                    read()
            for copies in (0, 2):
                write()
                inventory["install_lock_artifacts"] *= copies
                write_record("archive-provenance.json", inventory)
                with self.subTest(copies=copies), self.assertRaises(ValueError):
                    read()
            # Even matching empty lists cannot describe this CLI installation.
            previous = lock["dependency_checksums"], build["verified_package_archives"]
            lock["dependency_checksums"] = {}
            build["verified_package_archives"] = {"adze-cli": served["adze-cli"]}
            write()
            with self.subTest(omitted_dependencies=True), self.assertRaises(ValueError):
                read()
            lock["dependency_checksums"], build["verified_package_archives"] = previous
            write()
            image.write_bytes(b"X" + data[1:])
            altered = {**build, "retained": {**build["retained"], "sha256": proof["fingerprint"](image)}}
            (install / "verified-build.json").write_text(json.dumps(altered), "utf-8")
            with self.assertRaises(ValueError):
                read()
            write()
            self.assertEqual(data, read()[0])


if __name__ == "__main__":
    unittest.main()
