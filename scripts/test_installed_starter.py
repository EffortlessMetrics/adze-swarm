"""Fast refusal controls for the local starter rehearsal. No build or install."""

import json
import runpy
import tempfile
import unittest
from pathlib import Path

proof = runpy.run_path(str(Path(__file__).with_name("check-installed-starter.py")))


class StarterTests(unittest.TestCase):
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


if __name__ == "__main__":
    unittest.main()
