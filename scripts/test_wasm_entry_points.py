"""Check the checkout's Bash entry points without installing or building anything."""

import html
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
TARGET = "wasm32-unknown-unknown"
BINDINGS = ("wasm-demo/pkg/adze_wasm_demo.js", "wasm-demo/pkg/adze_wasm_demo_bg.wasm")

# PATH contains only the interpreters, dirname and these recording tools.
# Record cleanup too. Only the two generated files may be removed.
TOOL = r'''#!/usr/bin/env python3
import json, os, sys
from pathlib import Path

name = Path(sys.argv[0]).name
args = sys.argv[1:]
with open(os.environ["LOG"], "a", encoding="utf-8") as f:
    print(json.dumps([os.getcwd(), name, args]), file=f)
outputs = json.loads(os.environ["BINDINGS"])
if name == "rm":
    if args != ["-f", "--", *outputs] or Path.cwd() != Path(os.environ["CHECKOUT"]):
        sys.exit(92)
    for path in outputs:
        Path(path).unlink(missing_ok=True)
    sys.exit(0)
if name == "cargo" and os.environ.get("RUSTUP_AUTO_INSTALL") != "0":
    sys.exit("rustup auto-install is enabled")
if name == "cargo" and args[0] == "build":
    sys.exit(int(os.environ["BUILD_EXIT"]))
if name == "cargo" and args[0] == "metadata":
    print(json.dumps({"target_directory": os.environ["OUTPUT"]}))
elif name == "wasm-bindgen" and args == ["--version"]:
    print("wasm-bindgen", os.environ["VERSION"])
elif name == "wasm-bindgen":
    for path in outputs:
        Path(path).write_bytes(b"generated")
    sys.exit(int(os.environ["BIND_EXIT"]))
else:
    sys.exit(91)
'''


class WasmEntryPoints(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="adze wasm λ ")
        self.addCleanup(scratch.cleanup)
        root = Path(scratch.name).resolve()
        self.repo, self.caller, self.tools = root / "checkout", root / "caller", root / "bin"
        self.log = root / "commands"
        self.output = root / "custom output"
        for path in ("runtime/build-wasm-demo.sh", "runtime/build-wasm.sh", "wasm-demo/build.sh"):
            dest = self.repo / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / path, dest)
        (self.repo / "Cargo.lock").write_text(
            '[[package]]\nname = "wasm-bindgen"\nversion = "1.2.3"\n', encoding="utf-8"
        )
        self.tools.mkdir()
        for name in ("bash", "dirname", "python3"):
            path = sys.executable if name == "python3" else shutil.which(name)
            self.assertIsNotNone(path, name)
            (self.tools / name).symlink_to(path)
        for name in ("cargo", "wasm-bindgen", "wasm-pack", "rustup", "rm"):
            tool = self.tools / name
            tool.write_text(TOOL, encoding="utf-8")
            tool.chmod(0o700)

        for directory in (self.caller, self.repo, self.repo / "runtime"):
            for name in ("pkg", "wasm-demo/pkg"):
                path = directory / name
                path.mkdir(parents=True)
                (path / "keep").write_bytes(b"unrelated bytes\n")
        self.bindings = [self.repo / name for name in BINDINGS]
        for path in self.bindings:
            path.write_bytes(b"previous")
        self.before = self.snapshot()

    def snapshot(self):
        return {
            p: p.read_bytes() for folder in (self.repo, self.caller)
            for p in folder.rglob("*") if p.is_file() and p not in self.bindings
        }

    def invoke(self, path, *, cwd=None, version="1.2.3", build_exit=0, bind_exit=0):
        result = subprocess.run(
            ["bash", str(self.repo / path)],
            cwd=cwd or self.caller,
            env={
                "PATH": str(self.tools),
                "LOG": str(self.log),
                "OUTPUT": str(self.output),
                "VERSION": version,
                "BUILD_EXIT": str(build_exit),
                "BIND_EXIT": str(bind_exit),
                "BINDINGS": json.dumps(BINDINGS),
                "CHECKOUT": str(self.repo),
                "CDPATH": str(self.caller),
                "RUSTUP_AUTO_INSTALL": "1",
                "PYTHONUTF8": "1",
            },
            text=True, encoding="utf-8", capture_output=True, timeout=15, check=False,
        )
        self.assertEqual(self.snapshot(), self.before)
        lines = self.log.read_text(encoding="utf-8").splitlines() if self.log.exists() else []
        self.calls = []
        self.cleanups = 0
        for directory, tool, argv in map(json.loads, lines):
            self.assertNotIn(tool, {"rustup", "wasm-pack"}, (tool, argv))
            self.assertEqual(Path(directory), self.repo)
            if tool == "rm":
                self.assertEqual(argv, ["-f", "--", *BINDINGS])
                self.cleanups += 1
            else:
                self.calls.append((tool, argv))
        return result

    def test_legacy_demo_builds_only_the_canonical_example(self):
        result = self.invoke("runtime/build-wasm-demo.sh")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.calls, [
            ("wasm-bindgen", ["--version"]),
            ("cargo", ["build", "--locked", "--release", "--target", TARGET, "-p", "adze-wasm-demo"]),
            ("cargo", ["metadata", "--format-version", "1", "--locked", "--no-deps"]),
            ("wasm-bindgen", [
                "--target", "web", "--no-typescript", "--out-dir", "wasm-demo/pkg",
                str(self.output / TARGET / "release" / "adze_wasm_demo.wasm"),
            ]),
        ])
        self.assertIn("--bind 127.0.0.1", result.stdout)
        self.assertEqual([p.read_bytes() for p in self.bindings], [b"generated"] * 2)

    def test_direct_build_disables_automatic_toolchain_installation(self):
        result = self.invoke("wasm-demo/build.sh")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual([name for name, _ in self.calls], [
            "wasm-bindgen", "cargo", "cargo", "wasm-bindgen",
        ])

    def test_wrong_cli_version_stops_before_build(self):
        result = self.invoke("runtime/build-wasm-demo.sh", cwd=self.repo / "runtime", version="0.1.0")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("=1.2.3", result.stderr)
        self.assertFalse(any(p.exists() for p in self.bindings))
        self.assertEqual(self.calls, [("wasm-bindgen", ["--version"])])

    def test_server_instructions_require_a_successful_build(self):
        command = (
            "./wasm-demo/build.sh &&\n"
            "  python3 -m http.server 8000 --bind 127.0.0.1 --directory wasm-demo"
        )
        readme = (ROOT / "wasm-demo/README.md").read_text(encoding="utf-8")
        page = (ROOT / "runtime/wasm-demo/index.html").read_text(encoding="utf-8")
        notice = (ROOT / "wasm-demo/playground.js").read_text(encoding="utf-8")
        self.assertIn(command, readme)
        self.assertIn(command, html.unescape(page))
        self.assertIn(command.replace("\n", r"\n"), notice)

    def test_failed_demo_build_never_runs_the_generator(self):
        result = self.invoke("runtime/build-wasm-demo.sh", cwd=self.repo, build_exit=9)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual([name for name, _ in self.calls], ["wasm-bindgen", "cargo"])
        self.assertNotIn("Serve the demo", result.stdout)
        self.assertFalse(any(p.exists() for p in self.bindings))

    def test_failed_generator_discards_partial_bindings(self):
        result = self.invoke("wasm-demo/build.sh", bind_exit=23)
        self.assertEqual(result.returncode, 23, result.stderr)
        self.assertFalse(any(p.exists() for p in self.bindings))
        self.assertNotIn("Serve the demo", result.stdout)

    def test_symlinked_package_never_reaches_caller_files(self):
        package = self.repo / "wasm-demo/pkg"
        other = self.caller / "wasm-demo/saved"
        package.rename(other)
        package.symlink_to(other, target_is_directory=True)
        self.before = self.snapshot()
        result = self.invoke("runtime/build-wasm-demo.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("symlinked", result.stderr)
        self.assertEqual(self.cleanups, 0)
        self.assertEqual(self.calls, [])

    def test_symlinked_demo_directory_cannot_remove_sibling_outputs(self):
        other = self.caller / "alternate-demo"
        (self.repo / "wasm-demo").rename(other)
        # A linked destination may have none of our own build safeguards.
        (other / "build.sh").write_text("exit 0\n", encoding="utf-8")
        (self.repo / "wasm-demo").symlink_to(other, target_is_directory=True)
        for name in BINDINGS:
            (self.caller / name).write_bytes(b"unrelated")
        self.before = self.snapshot()
        result = self.invoke("runtime/build-wasm-demo.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.cleanups, 0)
        self.assertEqual(self.calls, [])
        self.assertFalse(self.log.exists())

    def test_linked_child_build_cannot_report_success(self):
        other = self.caller / "build.sh"
        other.write_text("exit 0\n", encoding="utf-8")
        build = self.repo / "wasm-demo/build.sh"
        build.unlink()
        build.symlink_to(other)
        self.before = self.snapshot()
        result = self.invoke("runtime/build-wasm-demo.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.log.exists())
        self.assertEqual([p.read_bytes() for p in self.bindings], [b"previous"] * 2)

    def test_renamed_demo_directory_cannot_remove_sibling_outputs(self):
        other = self.repo / "alternate-demo"
        shutil.copytree(self.repo / "wasm-demo", other)
        self.before = self.snapshot()
        result = self.invoke("alternate-demo/build.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.cleanups, 0)
        self.assertEqual(self.calls, [])
        self.assertEqual([p.read_bytes() for p in self.bindings], [b"previous"] * 2)

    def test_directory_names_ending_in_a_newline_stay_distinct(self):
        for directory, entry in [("wasm-demo", "build.sh"), ("runtime", "build-wasm-demo.sh")]:
            with self.subTest(entry=entry):
                copy = self.repo / (directory + "\n")
                shutil.copytree(self.repo / directory, copy)
                self.before = self.snapshot()
                result = self.invoke(copy / entry)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(self.cleanups, 0)
                self.assertEqual(self.calls, [])
                self.assertEqual([p.read_bytes() for p in self.bindings], [b"previous"] * 2)

    def test_symlinked_launcher_never_runs_the_callers_build(self):
        link = self.caller / "runtime/build-wasm-demo.sh"
        link.parent.mkdir()
        link.symlink_to(self.repo / "runtime/build-wasm-demo.sh")
        (self.caller / "wasm-demo/build.sh").write_text("exit 0\n", encoding="utf-8")
        self.before = self.snapshot()
        result = self.invoke(link)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.cleanups, 0)
        self.assertEqual(self.calls, [])

    def test_linked_runtime_build_cannot_build_the_callers_crate(self):
        link = self.caller / "runtime/build-wasm.sh"
        link.parent.mkdir()
        link.symlink_to(self.repo / "runtime/build-wasm.sh")
        self.before = self.snapshot()
        result = self.invoke(link)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.log.exists())

    def test_linked_runtime_directory_cannot_redirect_cargo(self):
        link = self.caller / "runtime"
        link.symlink_to(self.repo / "runtime", target_is_directory=True)
        self.before = self.snapshot()
        result = self.invoke(link / "build-wasm.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.log.exists())

    def test_runtime_build_selects_only_the_runtime(self):
        result = self.invoke("runtime/build-wasm.sh")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.cleanups, 0)
        self.assertEqual([p.read_bytes() for p in self.bindings], [b"previous"] * 2)
        self.assertEqual(self.calls, [("cargo", [
            "build", "--locked", "-p", "adze", "--target", TARGET,
            "--no-default-features", "--features", "wasm",
        ])])

    def test_failed_runtime_build_propagates_the_cargo_exit(self):
        result = self.invoke("runtime/build-wasm.sh", cwd=self.repo / "runtime", build_exit=73)
        self.assertEqual(result.returncode, 73)
        self.assertEqual(len(self.calls), 1)
        self.assertNotIn("Built", result.stdout)


if __name__ == "__main__":
    unittest.main()
