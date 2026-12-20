"""Fast controls for timing the installed starter. No compiler or clock required."""

import copy
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest

fixture = Path(__file__).parent / "fixtures/package-starter/timing.py"
proof = runpy.run_path(str(fixture))


class TimingTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.project = Path(temp.name).resolve()
        self.target = self.project / "target/debug"
        self.binary = self.target / "examples" / ("parse.exe" if os.name == "nt" else "parse")
        self.binary.parent.mkdir(parents=True)
        self.binary.write_bytes(b"original")
        self.library = self.target / "deps/libcalc-a52.rlib"
        self.library.parent.mkdir()
        self.library.write_bytes(b"initial")
        (self.target / "deps/libdep.rlib").write_bytes(b"dependency")
        self.log = [
            self.artifact("dep", "lib", self.target / "deps/libdep.rlib"),
            self.artifact("calc", "lib", self.library),
            self.artifact("parse", "example", self.binary),
            {"reason": "build-finished", "success": True},
        ]

    def artifact(self, name, kind, product):
        source = self.project / ("src/lib.rs" if kind == "lib" else f"examples/{name}.rs")
        return {"reason": "compiler-artifact", "fresh": False,
                "manifest_path": str(self.project / ("other" if name == "dep" else ".") / "Cargo.toml"),
                "features": ["default", "pure-rust"],
                "target": {"name": name, "kind": [kind], "src_path": str(source)},
                "profile": {"opt_level": "0", "debuginfo": 0, "debug_assertions": True,
                            "overflow_checks": True, "test": False},
                "filenames": [str(product)], "executable": str(product) if kind == "example" else None}

    def report(self, log, phase="cold", previous=None):
        stdout = b"\n".join(json.dumps(obj).encode() for obj in log)
        binary, report = proof["build_report"](stdout, self.project, phase, previous)
        self.assertEqual(self.binary, binary)
        return report

    def test_runner_label_checked_before_installation(self):
        script = Path(__file__).with_name("check-installed-starter.py")
        output = self.project / "new"
        vendor = self.project / "vendor"
        vendor.mkdir()
        for label in ("", "not a class", "a" * 65, "../runner"):
            result = subprocess.run([sys.executable, str(script), "--measure-starter", label,
                                     "--vendor", str(vendor), "--output", str(output),
                                     "--candidate", "0" * 40], capture_output=True)
            self.assertEqual(result.returncode, 1)
            self.assertIn(b"short runner class", result.stderr)
            self.assertFalse(output.exists())

    def test_builds_distinguish_reuse_from_an_edit(self):
        cold = self.report(self.log)
        self.assertEqual((3, 0), (cold["artifacts"], cold["fresh"]))
        warm = copy.deepcopy(self.log)
        for item in warm[:-1]:
            item["fresh"] = True
        second = self.report(list(reversed(warm[:-1])) + warm[-1:], "warm", cold)
        self.assertEqual((3, 3), (second["artifacts"], second["fresh"]))
        edited = copy.deepcopy(self.log)
        edited[0]["fresh"] = True
        self.binary.write_bytes(b"extended")
        self.library.write_bytes(b"extended library")
        third = self.report(edited, "edited", second)
        self.assertEqual((3, 1), (third["artifacts"], third["fresh"]))

    def test_probe_must_build_the_right_example_with_the_edited_library(self):
        previous = self.report(self.log)
        probe = copy.deepcopy(self.log)
        probe[0]["fresh"] = probe[1]["fresh"] = True
        binary = self.binary.with_name("timing" + self.binary.suffix)
        binary.write_bytes(b"timed")
        probe[2] = self.artifact("timing", "example", binary)

        def check(log):
            stdout = b"\n".join(json.dumps(obj).encode() for obj in log)
            actual, _ = proof["build_report"](stdout, self.project, "probe", previous)
            self.assertEqual(binary, actual)

        check(probe)
        with self.assertRaises(ValueError):
            check(probe[1:])
        for index in (1, 2):
            changed = copy.deepcopy(probe)
            changed[index]["target"]["src_path"] = str(self.project / "examples/parse.rs")
            with self.subTest(index=index), self.assertRaises(ValueError):
                check(changed)
        self.library.write_bytes(b"other lib")
        with self.assertRaises(ValueError):
            check(probe)

    def test_no_partial_or_malformed_builds(self):
        for log in ([], self.log[:-1], self.log[1:3] + self.log[-1:] * 2, self.log[::-1],
                    self.log[:1] + self.log[2:], self.log[:2] + self.log[-1:],
                    self.log[:1] + self.log, self.log[2:3] + self.log):
            with self.subTest(log=log), self.assertRaises(ValueError):
                self.report(log)
        for index, change in [(-1, {"success": 1}), (-1, {"success": False}),
                              (0, {"fresh": 0}), (0, {"fresh": True}),
                              (1, {"manifest_path": "foreign/Cargo.toml"}),
                              (2, {"features": ["other"]}), (2, {"executable": "elsewhere"}),
                              (2, {"filenames": [str(self.library)]}),
                              (2, {"manifest_path": "other/Cargo.toml"})]:
            log = copy.deepcopy(self.log)
            log[index].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.report(log)

    def test_reject_profile_overrides_in_any_artifact(self):
        for key, value in (("debuginfo", 2), ("debuginfo", False), ("opt_level", "3"),
                           ("debug_assertions", False), ("overflow_checks", False), ("test", True)):
            for index in range(3):
                log = copy.deepcopy(self.log)
                log[index]["profile"][key] = value
                with self.subTest(index=index, key=key, value=value), self.assertRaisesRegex(ValueError, "profile"):
                    self.report(log)

    def test_bind_library_to_target_and_require_real_products(self):
        cold = self.report(self.log)
        warm = copy.deepcopy(self.log)
        for item in warm[:-1]:
            item["fresh"] = True
        wrong = copy.deepcopy(warm)
        wrong[0]["filenames"], wrong[1]["filenames"] = warm[1]["filenames"], warm[0]["filenames"]
        with self.assertRaises(ValueError):
            self.report(wrong, "warm", cold)
        changed = copy.deepcopy(warm)
        changed[0]["target"]["name"] = "unrelated"
        with self.assertRaises(ValueError):
            self.report(changed, "warm", cold)
        self.library.write_bytes(b"replacement")
        with self.assertRaises(ValueError):
            self.report(warm, "warm", cold)
        self.library.unlink()
        with self.assertRaises(ValueError):
            self.report(warm, "warm", cold)

    def test_changed_or_stale_output_fails(self):
        cold = self.report(self.log)
        warm = copy.deepcopy(self.log)
        for item in warm[:-1]:
            item["fresh"] = True
        self.report(warm, "warm", cold)
        with self.assertRaises(ValueError):
            self.report(warm[1:], "warm", cold)
        with self.assertRaises(ValueError):
            self.report(self.log, "warm", cold)
        with self.assertRaises(ValueError):
            self.report(self.log, "edited", cold)
        self.binary.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            self.report(warm, "warm", cold)
        with self.assertRaises(ValueError):
            self.report(self.log, "edited", cold)
        self.library.write_bytes(b"new library")
        for index in (1, 2):
            edited = copy.deepcopy(self.log)
            edited[index]["fresh"] = True
            with self.subTest(index=index), self.assertRaises(ValueError):
                self.report(edited, "edited", cold)

    def test_missing_and_redirected_binary_fail(self):
        self.binary.unlink()
        with self.assertRaises((OSError, ValueError)):
            self.report(self.log)
        try:
            self.binary.symlink_to(self.library)
        except OSError:
            return  # Creating symlinks can require extra privileges on Windows.
        with self.assertRaises(ValueError):
            self.report(self.log)

    def test_repeated_parse_requires_the_full_sample(self):
        raw = b"\n".join(str(n).encode() for n in range(1, 31))
        result = proof["parse_samples"](raw + b"\n", b"")
        self.assertEqual(list(range(1, 31)), result["samples_ns"])
        self.assertEqual(15.5, result["median_ns"])
        self.assertGreater(result["stdev_ns"], 0)
        for output in (b"", raw[2:], raw + b"\n31", b"0" + raw[1:], b"-" + raw, b"abc\n" + raw):
            with self.subTest(output=output), self.assertRaises(ValueError):
                proof["parse_samples"](output, b"")
        with self.assertRaises(ValueError):
            proof["parse_samples"](raw, b"wrong result")


if __name__ == "__main__":
    unittest.main()
