"""Fast refusal controls for the local starter rehearsal. No build or install."""

import runpy
import tempfile
import unittest
from pathlib import Path

proof = runpy.run_path(str(Path(__file__).with_name("check-installed-starter.py")))


class StarterTests(unittest.TestCase):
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
        error = b'unexpected token "@", expected one of: number at 1:5 (bytes 4..5)\r\n1 + @\r\n    ^\r\n'
        parse("1 + @", b"", error, None)
        for stdout, stderr in [
            (b"Number(1)", error),
            (b"", error.replace(b"4..5", b"0..1")),
            (b"", error.replace(b"@", b"~", 1)),
            (b"", error.replace(b"    ^", b"^")),
            (b"", b"cargo failed"),
        ]:
            with self.subTest(stderr=stderr), self.assertRaises(ValueError):
                parse("1 + @", stdout, stderr, None)
        with self.assertRaises(ValueError):
            parse("9 ~ 2", proof["PRECEDENCE"], b"", proof["SUBTRACTION"])

    def test_unrelated_build_errors_do_not_count_as_the_expected_break(self):
        header = "error: failed to run custom build command for `calc v0.1.0 (/tmp/calc)`"
        cause = (
            "  --- stderr\n"
            "  Failed to build pure-Rust parser: checking grammars in src/lib.rs\n"
            "    Caused by: Failed to convert grammar JSON to IR\n"
            "    Caused by: grammar.js source validation failed\n"
            "    Caused by: Symbol 'MissingOperand880' referenced in 'Expr_Sub' not found"
        )
        check = proof["expected_break"]
        check(f"{header}\n{cause}\n".encode())
        for wrong in [
            f"error: failed to download adze\n{cause}",
            f"{header}\n{cause}\nerror: unrelated failure",
            f"{header}\n{cause.replace('Expr_Sub', 'Expr')}",
            f"{header}\n{cause.replace('  --- stderr', '  --- stdout')}",
            f"{header}\n{cause.replace('grammar.js source validation failed', 'unrelated')}",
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
                        "packages": [{"id": "project", "source": None,
                                      "manifest_path": str(root / "Cargo.toml")}, dep]}
            check = proof["check_lock"]
            check(root, metadata, vendor, selected)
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
        import json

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
                    "source": {"commit": candidate, "tree": tree}, "package_first_qualified": True}

            def select():
                file("archive-provenance.json", json.dumps(data).encode())
                return proof["original_packages"](base, candidate, tree, version, [name])

            expected = {"package": archive["sha256"], "files": {"lib.rs": "abc"}}
            self.assertEqual(expected, select()[name][1])
            for obj, field, wrong in [
                (data["source"], "tree", candidate), (data, "selected_version", "other"),
                (data, "archives", [row, row]), (data, "ordered_crates", []),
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
        import hashlib
        import json

        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            evidence = base / "adze-release-evidence"
            install = evidence / "install"
            install.mkdir(parents=True)
            candidate, tree = "a" * 40, "b" * 40
            target, version = "x86_64-unknown-linux-gnu", "0.10.0"
            data = b"fixture only, never executed"
            digest = hashlib.sha256(data).hexdigest()
            image = install / "compiler-image.bin"
            served = "d" * 64
            report = {"source_commit": candidate, "version": version, "target": target,
                      "crates": [{"name": "adze-cli", "version": version, "checksum": served}],
                      "package_first_qualified": True}
            build = {
                "source": {"source_commit": candidate, "source_tree": tree, "selected_version": version},
                "installed": {"size_bytes": len(data), "sha256": digest},
                "retained": {"bytes": len(data), "sha256": digest, "path": "install/compiler-image.bin"},
            }

            def read():
                return proof["retained_cli"](base, candidate, tree, version, target)

            def write():
                image.write_bytes(data)
                raw = json.dumps(report).encode()
                (base / "receipt.json").write_bytes(raw)
                (evidence / "journey-observations.json").write_bytes(raw)
                record = json.dumps(build).encode()
                (install / "verified-build.json").write_bytes(record)
                inventory = {
                    "archives": [{"name": "adze-cli", "version": version, "served": {"sha256": served}}],
                    "installed_image_observation": {"observed_image": build["installed"]},
                    "install_build_artifacts": [build["retained"], {
                        "path": "install/verified-build.json", "bytes": len(record),
                        "sha256": hashlib.sha256(record).hexdigest(),
                    }],
                }
                (evidence / "archive-provenance.json").write_text(json.dumps(inventory), "utf-8")

            write()
            self.assertEqual(data, read()[0])
            for obj, key, wrong in [
                (report, "source_commit", "c" * 40), (report, "target", "x86_64-pc-windows-msvc"),
                (report["crates"][0], "checksum", "c" * 64),
                (report, "version", "9.0.0"), (report, "package_first_qualified", False),
                (build["source"], "source_tree", "c" * 40), (build["installed"], "sha256", "f" * 64),
                (build["retained"], "bytes", 1), (build["retained"], "path", "other.bin"),
            ]:
                previous, obj[key] = obj[key], wrong
                write()
                with self.subTest(key=key), self.assertRaises(ValueError):
                    read()
                obj[key] = previous
            write()
            (base / "receipt.json").write_bytes(b"{}")
            with self.assertRaises(ValueError):
                read()
            write()
            with (install / "verified-build.json").open("ab") as record:
                record.write(b" ")
            with self.assertRaises(ValueError):
                read()
            write()
            image.write_bytes(b"X" + data[1:])
            build["retained"]["sha256"] = proof["fingerprint"](image)
            (install / "verified-build.json").write_text(json.dumps(build), "utf-8")
            with self.assertRaises(ValueError):
                read()


if __name__ == "__main__":
    unittest.main()
