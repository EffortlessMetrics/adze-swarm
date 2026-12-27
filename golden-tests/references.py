#!/usr/bin/env python3
"""Inspect golden fixtures without updating Adze's expected output."""

import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys


# Legacy Python cases can fail to parse and have no baseline. Keep the reviewed
# pairs explicit so deleting both files cannot silently reduce coverage.
LANGUAGES = {
    "javascript": (".js", "Program", {"canary_expression"}),
    "go": (".go", "SourceFile", {"canary_declaration"}),
    "python": (".py", "Module", {"deeply_nested", "empty", "simple_program", "unicode_identifiers"}),
}


def fixture(directory, name, extension):
    if (Path(name).name != name or not name.endswith(extension)
            or any(ch in name for ch in "/\\:")):
        raise ValueError(f"expected a fixture filename ending in {extension}")
    path = directory / "fixtures" / name
    if path.parent.is_symlink() or path.is_symlink() or not path.is_file():
        raise ValueError(f"missing fixture or symlink: {path}")
    return path


def check(directory, extension, root_kind, required):
    expected = directory / "expected"
    if expected.is_symlink():
        raise ValueError(f"expected a reference directory, found symlink: {expected}")
    stems = required.union(
        path.stem for path in expected.iterdir()
        if path.suffix in {".sexp", ".sha256"} and not path.name.endswith(".actual.sexp")
    )
    for stem in sorted(stems):
        fixture(directory, stem + extension, extension)
        tree = expected / (stem + ".sexp")
        digest = expected / (stem + ".sha256")
        for path in (tree, digest):
            if path.is_symlink() or not path.is_file():
                raise ValueError(f"missing reference or symlink: {path}")
        data = tree.read_bytes()
        if not data.strip():
            raise ValueError(f"empty projection: {tree}")
        prefix = ("(" + root_kind).encode("ascii")
        if not data.startswith((prefix + b"\n", prefix + b' "')):
            raise ValueError(f"{tree}: expected an Adze {root_kind} projection. "
                             "Keep upstream output separate.")
        if hashlib.sha256(data).hexdigest() != digest.read_text(encoding="ascii").strip():
            raise ValueError(f"{tree} does not match {digest.name}. "
                             "Check line endings and review both files.")
    print(f"{directory.name}: {len(stems)} reference pairs match their digests")


def preview(path):
    # Keep stdout empty on failure, including a CLI that prints a partial tree.
    result = subprocess.run(
        ["tree-sitter", "parse", str(path)],
        cwd=os.environ.get("TREE_SITTER_GRAMMAR_DIR") or None,
        stdout=subprocess.PIPE,
        check=True,
    )
    if not result.stdout.strip():
        raise ValueError(f"tree-sitter produced no output for {path.name}")
    sys.stdout.buffer.write(result.stdout)


def main():
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="To update one Adze fixture, follow golden-tests/README.md. Never use upstream output as an Adze reference.",
        allow_abbrev=False,
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", choices=LANGUAGES, help="check saved trees and digests without parsing")
    mode.add_argument("--upstream", choices=LANGUAGES, help="print one Tree-sitter result to stdout")
    parser.add_argument("filename", nargs="?", help="fixture filename for --upstream")
    if len(sys.argv) == 1 or not sys.argv[1].startswith("-"):
        parser.error("use --check LANGUAGE or --upstream LANGUAGE FILENAME. "
                     "For Adze updates see golden-tests/README.md.")
    args = parser.parse_args()
    if bool(args.upstream) != (args.filename is not None):
        parser.error("supply a fixture filename only with --upstream")
    language = args.upstream or args.check
    directory = Path(__file__).resolve().parent / language
    if directory.is_symlink():
        parser.error(f"expected a language directory, found symlink: {directory}")
    extension, root_kind, required = LANGUAGES[language]
    try:
        if args.upstream:
            preview(fixture(directory, args.filename, extension))
        else:
            check(directory, extension, root_kind, required)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"Golden references: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
