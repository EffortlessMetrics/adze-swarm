#!/usr/bin/env python3
"""Exercise the real supported shell entrypoint with synthetic Cargo outcomes.

Only Cargo, formatting, and this test driver's recursive invocation are stubbed
inside an owned temporary checkout. The production shell and both existing
output guards run unchanged. These controls are not native Rust test evidence.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
TARGET = "support_tier_proof_commands"


def _bash() -> str:
    # On Windows, plain "bash" resolves to the WSL launcher, which cannot
    # consume the Windows paths this driver passes. Git Bash (MSYS) can, and
    # it provides the python3/cargo shims the shell entrypoint needs.
    if os.name == "nt":
        candidates = []
        git = shutil.which("git")
        if git:
            candidates.append(Path(git).resolve().parents[1] / "bin" / "bash.exe")
        candidates.append(
            Path(os.environ.get("ProgramFiles", "C:/Program Files")) / "Git" / "bin" / "bash.exe"
        )
        for candidate in candidates:
            if candidate.is_file():
                return str(candidate)
    return "bash"


def _posix(path: Path) -> str:
    # MSYS bash needs a POSIX path; a Windows path loses its backslashes.
    if os.name != "nt":
        return str(path)
    posix = path.as_posix()
    drive, _, rest = posix.partition(":")
    if rest:
        return f"/{drive.lower()}{rest}"
    return posix


BASH = _bash()


_SHIM_SOURCE = r"""
use std::process::{exit, Command};
fn main() {
    let exe = std::env::current_exe().expect("shim current exe");
    let script = exe.with_file_name("cargo");
    for python in ["python3", "python"] {
        match Command::new(python).arg(&script).args(std::env::args().skip(1)).status() {
            Ok(status) => exit(status.code().unwrap_or(1)),
            Err(_) => continue,
        }
    }
    exit(2)
}
"""
_SHIM_EXE: Path | None = None


def _shim_exe() -> Path | None:
    global _SHIM_EXE
    if _SHIM_EXE is not None:
        return _SHIM_EXE
    rustc = shutil.which("rustc")
    if rustc is None:
        return None
    directory = Path(tempfile.mkdtemp(prefix="adze cargo shim "))
    source = directory / "cargo_shim.rs"
    source.write_text(_SHIM_SOURCE, encoding="utf-8")
    output = directory / "cargo.exe"
    try:
        subprocess.run(
            [rustc, "-O", str(source), "-o", str(output)],
            check=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    _SHIM_EXE = output
    return output


def _write_fake_cargo(directory: Path) -> None:
    cargo = directory / "cargo"
    cargo.write_text(FAKE_CARGO, encoding="utf-8", newline="\n")
    cargo.chmod(0o755)
    if os.name == "nt":
        # Native Windows children (run-required-test.py) cannot execute the
        # extensionless shebang script, so give CreateProcess a compiled
        # cargo.exe shim that forwards to the same fake script.
        shim = _shim_exe()
        if shim is not None:
            shutil.copyfile(shim, directory / "cargo.exe")
CORE = [
    "-p", "adze", "-p", "adze-macro", "-p", "adze-tool",
    "-p", "adze-common", "-p", "adze-ir", "-p", "adze-glr-core",
    "-p", "adze-tablegen", "-p", "adze-engine",
]
SUMMARY = (
    "test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; "
    "0 filtered out; finished in 0.01s\n"
)
FAKE_CARGO = r'''#!/usr/bin/env python3
import json
import os
import sys
from pathlib import Path

argv = sys.argv[1:]
with Path(os.environ["QUALIFICATION_CALLS"]).open("a", encoding="utf-8") as log:
    log.write(json.dumps(argv) + "\n")
case = os.environ["QUALIFICATION_CASE"]
validator = any(target in argv for target in ("support_tier_proof_commands", "executed_proof", "proof_receipts"))
summary = os.environ["QUALIFICATION_SUMMARY"]
if argv[0] == "clippy":
    if (validator and case == "validator_lint") or (not validator and case == "core_lint"):
        raise SystemExit(29)
    raise SystemExit(0)
if argv[0] != "test":
    raise SystemExit(99)
if validator:
    if "--list" in argv:
        listed = int(summary.split(" passed", 1)[0].rsplit(" ", 1)[-1])
        for index in range(listed):
            sys.stdout.write(f"validator_regression_{index}: test\n")
        sys.stdout.write(f"\n{listed} tests, 0 benchmarks\n")
        raise SystemExit(0)
    if case == "zero":
        summary = summary.replace("15 passed", "0 passed")
    elif case == "ignored":
        summary = summary.replace("15 passed", "0 passed").replace("0 ignored", "15 ignored")
    elif case == "partially_ignored":
        summary = summary.replace("15 passed", "14 passed").replace("0 ignored", "1 ignored")
    elif case == "too_few":
        summary = summary.replace("15 passed", "14 passed")
    elif case == "too_many":
        summary = summary.replace("15 passed", "16 passed")
    elif case == "ignored_extra":
        summary = summary.replace("0 ignored", "1 ignored")
    elif case == "measured_extra":
        summary = summary.replace("0 measured", "1 measured")
    elif case == "filtered_extra":
        summary = summary.replace("0 filtered out", "1 filtered out")
    elif case == "duplicate":
        summary += summary
    elif case == "split":
        summary = summary.replace("15 passed", "7 passed") + summary.replace("15 passed", "8 passed")
    elif case == "missing":
        summary = "running 15 tests\n"
    elif case == "malformed":
        summary = "test result: ok. not-a-count passed; 0 failed;\n"
    elif case == "truncated":
        summary = summary.rstrip("\n")
    elif case == "failed":
        summary = summary.replace("ok.", "FAILED.").replace("0 failed", "1 failed")
    sys.stdout.write(summary)
    raise SystemExit(37 if case == "child_nonzero" else 0)
sys.stdout.write(summary)
if "engine/parity/Cargo.toml" in argv:
    raise SystemExit(47 if case == "parity_failure" else 0)
if case == "core_failure" and "--doc" not in argv:
    raise SystemExit(41)
if case == "doc_failure" and "--doc" in argv:
    raise SystemExit(43)
'''


class SupportedQualificationControls(unittest.TestCase):
    def run_case(self, case: str):
        with tempfile.TemporaryDirectory(prefix="adze qualification λ ", ignore_cleanup_errors=True) as temporary:
            root = Path(temporary)
            (root / "scripts/lib").mkdir(parents=True)
            for relative in (
                "scripts/ci-supported.sh",
                "scripts/lib/required-test-output.sh",
                "scripts/run-required-test.py",
            ):
                shutil.copyfile(ROOT / relative, root / relative)
            # Avoid recursively executing this same suite in the fixture. No
            # production environment switch or bypass is introduced.
            (root / "scripts/test_support_tier_qualification.py").write_text(
                "import os\nraise SystemExit(23 if os.environ['QUALIFICATION_CASE'] "
                "== 'contract_failure' else 0)\n", encoding="utf-8", newline="\n"
            )
            formatter = root / "scripts/fmt-workspace.sh"
            formatter.write_text("#!/usr/bin/env bash\nexit 0\n", encoding="utf-8", newline="\n")
            formatter.chmod(0o755)
            binary_dir = root / "bin"
            binary_dir.mkdir()
            _write_fake_cargo(binary_dir)
            calls = root / "cargo-calls.jsonl"
            result = subprocess.run(
                [BASH, "scripts/ci-supported.sh"], cwd=root,
                env={
                    **os.environ,
                    "PATH": str(binary_dir) + os.pathsep + os.environ.get("PATH", ""),
                    "RUST_TEST_THREADS": "2",
                    "QUALIFICATION_CASE": case,
                    "QUALIFICATION_SUMMARY": SUMMARY,
                    "QUALIFICATION_CALLS": str(calls),
                },
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=20, check=False,
            )
            recorded = [json.loads(line) for line in calls.read_text().splitlines()] if calls.exists() else []
            return result, recorded

    def test_receipt_selector_manifest_docs_and_shallow_ranges(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            repo = root / "repo"
            repo.mkdir()
            # A hook can pass an absolute Git directory and index to both
            # the fixture writer and the selector. Keep both in the fixture.
            env = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}
            env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)

            def git(*args, cwd=repo):
                return subprocess.check_output(
                    ["git", "-c", "maintenance.auto=false", "-c", "gc.auto=0",
                     "-c", "user.name=Fixture", "-c", "user.email=fixture@localhost",
                     "-c", f"core.excludesFile={os.devnull}",
                     "-c", "commit.gpgSign=false", *args], cwd=cwd, text=True, env=env,
                ).strip()

            git("init", "-q")
            (repo / "scripts").mkdir()
            shutil.copy(ROOT / "scripts/run-required-test.py", repo / "scripts")
            git("add", ".")
            git("commit", "-qm", "base")
            _write_fake_cargo(root)
            event = root / "event.json"
            calls = root / "calls.jsonl"
            expected = [
                ["test", "--locked", "-p", "xtask", "--test", target, "--", *action]
                for target in ("executed_proof", "proof_receipts")
                for action in (["--list"], ["--format", "pretty"])
            ]

            def check(checkout, base, selected):
                calls.write_text("")
                event.write_text(json.dumps({"merge_group": {
                    "base_sha": base, "head_sha": git("rev-parse", "HEAD", cwd=checkout),
                }}))
                subprocess.run(
                    [BASH, _posix(ROOT / "scripts/check-proof-receipt-targets.sh")], cwd=checkout,
                    env={**env, "GITHUB_EVENT_PATH": str(event),
                         "PATH": str(root) + os.pathsep + os.environ["PATH"],
                         "QUALIFICATION_CALLS": str(calls), "QUALIFICATION_CASE": "success",
                         "QUALIFICATION_SUMMARY": SUMMARY}, check=True, timeout=20,
                )
                self.assertEqual([json.loads(line) for line in calls.read_text().splitlines()],
                                 expected if selected else [])

            for path in (
                "tool/Cargo.toml", "crates/common-type-ops-core/Cargo.toml",
                "xtask/src/proof/package_wide.rs", "xtask/tests/support/package_wide_ledger_rows.rs",
                "xtask/tests/support/package_wide_receipts.rs", "tool/README.md",
            ):
                with self.subTest(path=path):
                    base = git("rev-parse", "HEAD")
                    file = repo / path
                    file.parent.mkdir(parents=True, exist_ok=True)
                    file.write_text("fixture\n")
                    git("add", path)
                    git("commit", "-qm", path)
                    check(repo, base, file.name != "README.md")
            shallow = root / "shallow"
            git("clone", "-q", "--depth=1", repo.as_uri(), str(shallow))
            self.assertEqual(git("rev-parse", "--is-shallow-repository", cwd=shallow), "true")
            check(shallow, base, True)

    def test_complete_target_runs_once_and_original_core_commands_survive(self):
        result, calls = self.run_case("success")
        self.assertEqual(result.returncode, 0, result.stdout.decode(errors="replace"))
        # Only the core tests start through the runner that refuses empty files.
        option, setting = calls[5][1:3]
        del calls[5][1:3]
        self.assertEqual(option, "--config")
        self.assertRegex(setting, r"^target\.\S+\.runner=\['.+', '.+/scripts/lib/run-test-shard\.sh'\]$")
        self.assertEqual(calls, [
            ["clippy", *CORE, "--all-targets", "--", "-D", "warnings"],
            ["clippy", "--locked", "-p", "xtask", "--lib", "--test", TARGET, "--", "-D", "warnings"],
            ["test", "--locked", "-p", "xtask", "--test", TARGET, "--", "--list"],
            ["test", "--locked", "-p", "xtask", "--test", TARGET, "--", "--nocapture"],
            [
                "test", "--locked", "--manifest-path", "engine/parity/Cargo.toml", "--target-dir",
                "engine/parity/target", "--test", "same_results", "--test", "stops", "--", "--test-threads=2", "--quiet",
            ],
            ["test", *CORE, "--lib", "--tests", "--bins", "--", "--test-threads=2", "--quiet"],
            ["test", "-p", "adze-glr-core", "--features", "serialization", "--doc", "--", "--test-threads=2", "--quiet"],
        ])
        self.assertIn(b"support-tier validator regressions (static screen only)", result.stdout)
        self.assertIn(b"15 passed tests in 1 complete summaries", result.stdout)

    def test_validator_natural_failure_cannot_borrow_a_passing_summary(self):
        result, calls = self.run_case("child_nonzero")
        self.assertEqual(result.returncode, 37, result.stdout.decode(errors="replace"))
        self.assertEqual(calls[-1], ["test", "--locked", "-p", "xtask", "--test", TARGET, "--", "--nocapture"])
        self.assertEqual(len(calls), 4)

    def test_validator_empty_ignored_missing_malformed_truncated_and_failed_refuse(self):
        for case in ("zero", "ignored", "missing", "malformed", "truncated", "failed"):
            with self.subTest(case=case):
                result, calls = self.run_case(case)
                self.assertNotEqual(result.returncode, 0, result.stdout.decode(errors="replace"))
                self.assertEqual(len(calls), 4)
                self.assertIn(TARGET, calls[-1])

    def test_validator_requires_one_complete_listed_suite(self):
        for case in (
            "partially_ignored", "too_few", "too_many", "ignored_extra",
            "measured_extra", "filtered_extra", "duplicate", "split",
        ):
            with self.subTest(case=case):
                result, calls = self.run_case(case)
                self.assertEqual(result.returncode, 1, result.stdout.decode(errors="replace"))
                self.assertEqual(len(calls), 4)
                self.assertIn(TARGET, calls[-1])

    def test_strict_validator_lint_failure_stops_before_execution(self):
        result, calls = self.run_case("validator_lint")
        self.assertEqual(result.returncode, 29)
        self.assertEqual(len(calls), 2)
        self.assertEqual(calls[-1][0], "clippy")
        self.assertIn(TARGET, calls[-1])

    def test_contract_controls_cannot_fail_open(self):
        result, calls = self.run_case("contract_failure")
        self.assertEqual(result.returncode, 23)
        self.assertEqual(len(calls), 1)

    def test_original_core_and_doctest_failures_still_propagate(self):
        for case, status, count in (
            ("core_lint", 29, 1), ("parity_failure", 47, 5), ("core_failure", 41, 6), ("doc_failure", 43, 7),
        ):
            with self.subTest(case=case):
                result, calls = self.run_case(case)
                self.assertEqual(result.returncode, status, result.stdout.decode(errors="replace"))
                self.assertEqual(len(calls), count)


if __name__ == "__main__":
    unittest.main(verbosity=2)
