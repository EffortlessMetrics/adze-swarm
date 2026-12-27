#!/usr/bin/env python3
"""Run the contributor commands on disposable fixtures, without parsing a grammar."""

import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest


ROOT = Path(__file__).resolve().parents[1]


class GoldenReferences(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory(prefix="adze references ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.base = self.root / "golden-tests"
        self.base.mkdir()
        for name in ("references.py", "generate_references.sh"):
            shutil.copy2(ROOT / "golden-tests" / name, self.base)
        self.environment = dict(os.environ, UPDATE_GOLDEN="1")
        self.environment.pop("TREE_SITTER_GRAMMAR_DIR", None)
        self.source, self.tree, self.digest = self.pair("javascript", "canary_expression.js")

    def pair(self, language, filename):
        directory = self.base / language
        source = directory / "fixtures" / filename
        tree = directory / "expected" / (source.stem + ".sexp")
        digest = tree.with_suffix(".sha256")
        source.parent.mkdir(parents=True, exist_ok=True)
        tree.parent.mkdir(exist_ok=True)
        source.write_bytes(b";\n")
        kind = {"javascript": "Program", "python": "Module", "go": "SourceFile"}[language]
        tree.write_bytes(f'({kind}\n  ";"\n)'.encode())
        digest.write_bytes(hashlib.sha256(tree.read_bytes()).hexdigest().encode())
        return source, tree, digest

    def snapshot(self):
        return {p: p.read_bytes() for p in self.base.rglob("*") if p.is_file()}

    def invoke(self, *args, status=0, wrapper=False):
        if wrapper:
            cmd = ["bash", "golden-tests/generate_references.sh"]
        else:
            cmd = [sys.executable, "-B", "golden-tests/references.py"]
        before = self.snapshot()
        result = subprocess.run(
            [*cmd, *args], cwd=self.root, env=self.environment,
            capture_output=True, timeout=20,
        )
        self.assertEqual(before, self.snapshot())
        self.assertEqual(result.returncode, status, result.stderr)
        if status:
            self.assertEqual(result.stdout, b"")
        return result

    def check_error(self, detail):
        result = self.invoke("--check", "javascript", status=1)
        self.assertIn(detail, result.stderr)

    def test_rejects_bare_and_legacy_generation_commands(self):
        for args in ([], ["javascript"], ["--check", "other"],
                     ["--upstream", "javascript"], ["--check", "go", "extra"]):
            with self.subTest(args=args):
                result = self.invoke(*args, status=2)
                self.assertIn(b"--check", result.stderr)
        self.assertIn(b"golden-tests/README.md", self.invoke(status=2).stderr)

    def test_check_all_languages_and_ignore_debug_artifact(self):
        self.tree.with_suffix(".actual.sexp").write_bytes(b"debug")
        self.pair("go", "canary_declaration.go")
        self.pair("python", "empty.py")
        self.pair("python", "simple_program.py")
        self.pair("python", "unicode_identifiers.py")
        _, nested, digest = self.pair("python", "deeply_nested.py")
        for language, count in (("javascript", 1), ("go", 1), ("python", 4)):
            with self.subTest(language=language):
                result = self.invoke("--check", language)
                self.assertIn(f"{language}: {count} reference pairs".encode(), result.stdout)
        nested.unlink()
        digest.unlink()
        self.assertIn(b"deeply_nested.sexp", self.invoke("--check", "python", status=1).stderr)

    def test_removing_both_files_does_not_shrink_coverage(self):
        self.pair("javascript", "other.js")
        self.tree.unlink()
        self.digest.unlink()
        self.check_error(b"canary_expression.sexp")

    def test_detects_unpaired_new_reference(self):
        _, _, digest = self.pair("javascript", "other.js")
        digest.unlink()
        self.check_error(b"other.sha256")

    def test_digest_covers_the_exact_bytes(self):
        self.tree.write_bytes(self.tree.read_bytes() + b"\n")
        self.check_error(b"does not match")
        self.tree.write_bytes(b"\n")
        self.digest.write_bytes(hashlib.sha256(b"\n").hexdigest().encode())
        self.check_error(b"empty projection")

    def test_matching_hash_cannot_turn_an_upstream_tree_into_a_reference(self):
        for content in (b"(program [0, 0] - [1, 0])", b"(Program [0, 0] - [1, 0])"):
            with self.subTest(content=content):
                self.tree.write_bytes(content)
                self.digest.write_bytes(hashlib.sha256(content).hexdigest().encode())
                self.check_error(b"expected an Adze Program projection")

    def test_check_needs_a_fixture(self):
        self.source.unlink()
        self.check_error(b"canary_expression.js")

    def test_upstream_requires_one_local_fixture(self):
        for name in ("canary_expression.go", "../../bad.js", r"..\bad.js", "missing.js"):
            with self.subTest(name=name):
                result = self.invoke("--upstream", "javascript", name, status=1)
                self.assertIn(b"fixture", result.stderr)

    @unittest.skipUnless(os.name == "posix", "requires symlink support")
    def test_does_not_follow_a_link_in_place_of_a_reference(self):
        self.tree.unlink()
        self.tree.symlink_to(self.source)
        self.check_error(b"symlink")

    @unittest.skipUnless(os.name == "posix", "POSIX executable stand-in")
    def test_wrapper_prints_only_upstream_output_and_forwards_failures(self):
        cli = self.root / "tree-sitter"
        cli.write_text(
            "#!/bin/sh\n"
            'test "$PWD" = "$TREE_SITTER_GRAMMAR_DIR" || exit 20\n'
            'test "$#" = 2 && test "$1" = parse && test "$2" = "$INPUT" || exit 21\n'
            'printf "%s" "$OUTPUT"\n'
            'exit "$CODE"\n',
            encoding="utf-8",
        )
        cli.chmod(0o755)
        self.environment.update(
            PATH=str(self.root) + os.pathsep + self.environment["PATH"],
            TREE_SITTER_GRAMMAR_DIR=str(self.base),
            INPUT=str(self.source), OUTPUT="(upstream)\n", CODE="0",
        )
        args = ("--upstream", "javascript", self.source.name)
        result = self.invoke(*args, wrapper=True)
        self.assertEqual(result.stdout, b"(upstream)\n")
        self.environment["CODE"] = "7"
        result = self.invoke(*args, wrapper=True, status=1)
        self.assertIn(b"exit status 7", result.stderr)
        self.environment.update(OUTPUT="", CODE="0")
        result = self.invoke(*args, wrapper=True, status=1)
        self.assertIn(b"no output", result.stderr)
        self.invoke("javascript", wrapper=True, status=2)


if __name__ == "__main__":
    unittest.main()
