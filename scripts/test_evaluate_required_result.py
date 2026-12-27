#!/usr/bin/env python3
"""Required-result and product-path contract tests (#995, #1027).

Job outcomes are simulated as environment inputs; path fixtures execute the
workflow detector over real Git commits. No Rust build or hosted run is needed.
Run: python3 scripts/test_evaluate_required_result.py
"""

from __future__ import annotations

import json
import os
import re
import runpy
import subprocess
import sys
import unittest
from collections.abc import Callable
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "evaluate-required-result.py"

RUST_PASS = {
    "EVENT_NAME": "merge_group",
    "DETECT_RESULT": "success",
    "RUST_NEEDED": "true",
    "DETECT_REASON": "event:merge_group",
    "ROUTE_RESULT": "success",
    "TARGET": "github",
    "TARGET_REASON": "merge_group_github_hosted",
    "FALLBACK_ALLOWED": "true",
    "SUPPORTED_RESULT": "success",
    "CPX42_RESULT": "skipped",
    "CX43_RESULT": "skipped",
    "CX33_RESULT": "skipped",
    "CX53_RESULT": "skipped",
    "GITHUB_RESULT": "success",
    "PR_ADMISSION_RESULT": "skipped",
}
PRODUCT_PASS = {
    "EVENT_NAME": "merge_group",
    "DETECT_RESULT": "success",
    "RUN_STABLE": "true",
    "RUN_UPGRADE": "false",
    "PRODUCT_LANE": "stable",
    "LINUX_UPGRADE": "skipped",
    "WINDOWS_UPGRADE": "skipped",
    "GITHUB_RUN_ATTEMPT": "1",
    "LINUX_UPGRADE_ATTEMPT": "",
    "WINDOWS_UPGRADE_ATTEMPT": "",
    "DETECT_REASON": "stable_surface:runtime/lib.rs",
    "STABLE_RESULT": "success",
    "WINDOWS_RESULT": "success",
    "PR_CANARY_RESULT": "skipped",
}


def run(kind: str, env: dict[str, str]) -> int:
    clean = {k: v for k, v in os.environ.items() if k not in RUST_PASS and k not in PRODUCT_PASS}
    return subprocess.run(
        [sys.executable, str(SCRIPT), kind],
        env={**clean, **env},
        capture_output=True,
        text=True,
        check=False,
    ).returncode


def rust(**overrides: str) -> int:
    return run("rust", {**RUST_PASS, **overrides})


def product(**overrides: str) -> int:
    return run("product", {**PRODUCT_PASS, **overrides})


STAGED_INSTALL_CASES = (
    "local_registry::provenance::tests::staged_install_handoff_uses_fresh_home_and_verified_index",
    "local_registry::provenance::tests::staged_install_matches_cargo_output_and_rechecks_the_retained_image",
    "local_registry::provenance::install_build::tests::staged_install_rejects_incomplete_or_unrelated_cargo_output",
    "local_registry::provenance::install_build::tests::staged_install_requires_exactly_one_matching_compiler_image",
    "local_registry::provenance::starter_resolution::tests::staged_install_checks_the_whole_starter_lock_and_metadata",
    "local_registry::install_lock::tests::staged_install_metadata_intent_failure_prevents_launch",
    "local_registry::install_lock::tests::staged_install_metadata_limits_and_deadline_refuse_partial_evidence",
    "local_registry::install_lock::tests::staged_install_metadata_rejects_missing_and_extra_entries",
    "local_registry::install_lock::tests::staged_install_metadata_preserves_exit_on_recording_failure",
    "local_registry::install_lock::tests::staged_install_metadata_cargo_refuses_a_missing_lock",
)


class ValidPassRows(unittest.TestCase):
    def test_valid_no_work_passes(self) -> None:
        self.assertEqual(0, rust(RUST_NEEDED="false", DETECT_REASON="no_rust_surface_changed"))
        self.assertEqual(0, product(RUN_STABLE="false", DETECT_REASON="no_stable_product_surface_changed"))
        self.assertEqual(0, product(RUN_STABLE="false", DETECT_REASON="no_stable_product_surface_changed",
                                    STABLE_RESULT="skipped", WINDOWS_RESULT="skipped"))
        self.assertEqual(0, product(RUN_STABLE="false", DETECT_REASON="no_stable_product_surface_changed",
                                    STABLE_RESULT="", WINDOWS_RESULT=""))

    def test_selected_proof_succeeds_passes(self) -> None:
        self.assertEqual(0, rust())
        self.assertEqual(0, product())
        for target, key in [
            ("cpx42", "CPX42_RESULT"), ("cx43", "CX43_RESULT"),
            ("cx33", "CX33_RESULT"), ("cx53", "CX53_RESULT"),
        ]:
            with self.subTest(target=target):
                self.assertEqual(0, rust(TARGET=target, GITHUB_RESULT="skipped", **{key: "success"}))

    def test_pull_request_admission_passes(self) -> None:
        self.assertEqual(0, rust(EVENT_NAME="pull_request", PR_ADMISSION_RESULT="success",
                                 SUPPORTED_RESULT="skipped", GITHUB_RESULT="skipped"))
        self.assertEqual(0, product(EVENT_NAME="pull_request", PR_CANARY_RESULT="success",
                                    STABLE_RESULT="skipped", WINDOWS_RESULT="skipped"))
        self.assertEqual(0, product(EVENT_NAME="pull_request", PR_CANARY_RESULT="success",
                                    STABLE_RESULT="", WINDOWS_RESULT=""))

    def test_each_selected_non_pr_event_requires_and_accepts_windows_success(self) -> None:
        for event in ("merge_group", "workflow_dispatch", "schedule"):
            with self.subTest(event=event):
                self.assertEqual(0, product(EVENT_NAME=event))


class FailRows(unittest.TestCase):
    def test_detector_fails(self) -> None:
        for bad in ["failure", "cancelled", "skipped", ""]:
            with self.subTest(bad=bad):
                self.assertEqual(1, rust(DETECT_RESULT=bad))
                self.assertEqual(1, product(DETECT_RESULT=bad))

    def test_selector_missing_or_malformed(self) -> None:
        for bad in ["", "tru", "True", "yes", " true"]:
            with self.subTest(bad=bad):
                self.assertEqual(1, rust(RUST_NEEDED=bad))
                self.assertEqual(1, product(RUN_STABLE=bad))

    def test_pull_request_selector_validated_before_pr_branch(self) -> None:
        pr = {"EVENT_NAME": "pull_request", "PR_CANARY_RESULT": "success", "STABLE_RESULT": "skipped"}
        self.assertEqual(1, product(**pr, RUN_STABLE=""))
        self.assertEqual(1, product(**pr, RUN_STABLE="garbage"))
        self.assertEqual(1, product(**pr, RUN_STABLE="false", DETECT_REASON=""))

    def test_selected_job_skipped_or_cancelled(self) -> None:
        for bad in ["skipped", "cancelled"]:
            with self.subTest(bad=bad):
                self.assertEqual(1, rust(GITHUB_RESULT=bad))
                self.assertEqual(1, rust(SUPPORTED_RESULT=bad))
                self.assertEqual(1, product(STABLE_RESULT=bad))
                self.assertEqual(1, rust(EVENT_NAME="pull_request", PR_ADMISSION_RESULT=bad))
                self.assertEqual(1, product(EVENT_NAME="pull_request", PR_CANARY_RESULT=bad))

    def test_dispatch_requires_the_selected_self_hosted_lane_to_succeed(self) -> None:
        for target in ("cpx42", "cx43", "cx33"):
            route = {
                "EVENT_NAME": "workflow_dispatch",
                "DETECT_REASON": "event:workflow_dispatch",
                "TARGET": target,
                "TARGET_REASON": f"{target}_idle",
                "FALLBACK_ALLOWED": "false",
                "GITHUB_RESULT": "skipped",
            }
            for result, expected in (("success", 0), ("failure", 1), ("skipped", 1), ("cancelled", 1)):
                with self.subTest(target=target, result=result):
                    self.assertEqual(expected, rust(**route, **{f"{target.upper()}_RESULT": result}))

    def test_selected_job_fails(self) -> None:
        self.assertEqual(1, rust(GITHUB_RESULT="failure"))
        self.assertEqual(1, rust(SUPPORTED_RESULT="failure"))
        self.assertEqual(1, product(STABLE_RESULT="failure"))
        self.assertEqual(1, rust(EVENT_NAME="pull_request", PR_ADMISSION_RESULT="failure"))
        self.assertEqual(1, product(EVENT_NAME="pull_request", PR_CANARY_RESULT="failure"))

    def test_upgrade_requires_explicit_selection_inside_a_qualified_group(self) -> None:
        self.assertEqual(0, product(RUN_UPGRADE="true"))
        for bad in ("", "tru", "True", "false "):
            with self.subTest(run_upgrade=bad):
                self.assertEqual(1, product(RUN_UPGRADE=bad))
        self.assertEqual(1, run("product", {k: v for k, v in PRODUCT_PASS.items() if k != "RUN_UPGRADE"}))
        self.assertEqual(1, product(RUN_UPGRADE="true", RUN_STABLE="false"))
        self.assertEqual(1, product(RUN_UPGRADE="true", EVENT_NAME="pull_request", PR_CANARY_RESULT="success"))
        self.assertEqual(1, product(RUN_UPGRADE="true", WINDOWS_RESULT="skipped"))
        self.assertEqual(1, product(RUN_UPGRADE="true", STABLE_RESULT="failure"))

    def test_requested_upgrade_requires_both_native_steps_and_jobs(self) -> None:
        requested = {
            "EVENT_NAME": "workflow_dispatch", "PRODUCT_LANE": "stable-with-upgrade",
            "RUN_UPGRADE": "true", "LINUX_UPGRADE": "success", "WINDOWS_UPGRADE": "success",
            "GITHUB_RUN_ATTEMPT": "2", "LINUX_UPGRADE_ATTEMPT": "2", "WINDOWS_UPGRADE_ATTEMPT": "2",
        }
        self.assertEqual(0, product(**requested))
        unsuccessful = ("skipped", "failure", "cancelled", "")
        for key, values in (
            ("PRODUCT_LANE", ("stable", "all", "", "unknown")),
            ("EVENT_NAME", ("pull_request", "schedule")),
            ("RUN_STABLE", ("false", "")),
            ("RUN_UPGRADE", ("false", "")),
            ("LINUX_UPGRADE", unsuccessful),
            ("WINDOWS_UPGRADE", unsuccessful),
            ("GITHUB_RUN_ATTEMPT", ("", "1")),
            ("LINUX_UPGRADE_ATTEMPT", ("", "1")),
            ("WINDOWS_UPGRADE_ATTEMPT", ("", "1")),
            ("STABLE_RESULT", unsuccessful),
            ("WINDOWS_RESULT", unsuccessful),
        ):
            for value in values:
                with self.subTest(field=key, value=value):
                    self.assertEqual(1, product(**{**requested, key: value}))
        for lane in ("stable", "all"):
            self.assertEqual(0, product(EVENT_NAME="workflow_dispatch", PRODUCT_LANE=lane))
        for lane in ("", "unknown"):
            self.assertEqual(1, product(EVENT_NAME="workflow_dispatch", PRODUCT_LANE=lane))

    def test_selected_windows_proof_missing_skipped_cancelled_failed_or_malformed(self) -> None:
        for event in ("merge_group", "workflow_dispatch", "schedule"):
            for bad in ("", "skipped", "cancelled", "failure", "succ", "Success", "success ", "success\n"):
                with self.subTest(event=event, windows_result=bad):
                    self.assertEqual(1, product(EVENT_NAME=event, WINDOWS_RESULT=bad))
            omitted = {key: value for key, value in PRODUCT_PASS.items() if key != "WINDOWS_RESULT"}
            omitted["EVENT_NAME"] = event
            with self.subTest(event=event, windows_result="omitted"):
                self.assertEqual(1, run("product", omitted))

    def test_route_unavailable(self) -> None:
        for bad in ["failure", "cancelled", "skipped", ""]:
            with self.subTest(route=bad):
                self.assertEqual(1, rust(ROUTE_RESULT=bad))
        self.assertEqual(1, rust(TARGET="github", FALLBACK_ALLOWED="false"))
        self.assertEqual(1, rust(TARGET="github", FALLBACK_ALLOWED=""))
        self.assertEqual(1, rust(TARGET="pr"))  # admission pseudo-target on a qualification event
        self.assertEqual(1, rust(TARGET="nowhere"))

    def test_result_output_absent_or_truncated(self) -> None:
        self.assertEqual(1, rust(RUST_NEEDED="false", DETECT_REASON=""))
        self.assertEqual(1, product(RUN_STABLE="false", DETECT_REASON=""))
        self.assertEqual(1, rust(TARGET=""))
        self.assertEqual(1, rust(TARGET="gith"))
        self.assertEqual(1, rust(GITHUB_RESULT=""))
        self.assertEqual(1, rust(GITHUB_RESULT="succ"))
        self.assertEqual(1, product(STABLE_RESULT=""))
        self.assertEqual(1, product(STABLE_RESULT="succ"))


CLI_REFERENCE_CHECKS = (
    ("packaged CLI reference", "--bin adze command_tests::packaged_command_table_matches_clap"),
    ("CLI projection names", "--bin adze command_tests::parse_defaults_and_projection_names"),
    ("CLI command help", "--test cli_test test_cli_help_for_every_command"),
    ("CLI usage errors", "--test cli_test test_cli_usage_errors_exit_two_before_running_commands"),
    ("CLI log filtering", "--test cli_test test_cli_verbose_respects_rust_log_and_keeps_stdout_clean"),
    ("verbose JSON output", "--test cli_test test_parse_static_json_mode_emits_document_json"),
)


def init_git_fixture(repo: Path) -> tuple[Callable[..., str], dict[str, str]]:
    """Keep both fixture commits and the scripts reading them in this repository."""
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)

    def git(*args: str) -> str:
        # Hundreds of short-lived repos need no detached maintenance after commits.
        return subprocess.check_output(
            [
                "git", "-c", "maintenance.auto=false", "-c", "gc.auto=0",
                "-c", "user.name=Guard fixture", "-c", "user.email=fixture@example.invalid",
                "-c", f"core.excludesFile={os.devnull}", *args,
            ],
            cwd=repo, env=env, text=True,
        ).strip()

    git("init", "--quiet", "--template=")
    return git, env


class WorkflowWiring(unittest.TestCase):
    def test_git_fixture_leaves_the_callers_index_alone(self) -> None:
        import tempfile
        from unittest import mock

        with tempfile.TemporaryDirectory() as tmp:
            caller = Path(tmp).resolve()
            git, env = init_git_fixture(caller)
            (caller / "staged").write_text("preserve me\n", encoding="utf-8")
            git("add", "staged")
            index = caller / ".git" / "index"
            before = index.read_bytes()
            hook = {
                "GIT_DIR": str(caller / ".git"),
                "GIT_WORK_TREE": str(caller),
                "GIT_INDEX_FILE": str(index),
            }
            # Without isolation, even a command in a different directory uses this index.
            with tempfile.TemporaryDirectory() as other:
                selected = subprocess.check_output(
                    ["git", "rev-parse", "--git-path", "index"], cwd=other,
                    env={**env, **hook}, text=True,
                ).strip()
                self.assertTrue(index.samefile(Path(other) / selected))
            settings = caller / "config"
            settings.write_text("[commit]\n\tgpgSign = invalid\n", encoding="utf-8")
            with mock.patch.dict(os.environ, hook, GIT_CONFIG_GLOBAL=str(settings)):
                result = self._product_path_selection("runtime/src/lib.rs")
                self.assertEqual("stable_surface:runtime/src/lib.rs", result["reason"])
                self.assertEqual(str(index), os.environ["GIT_INDEX_FILE"])
            self.assertEqual(before, index.read_bytes())

    def test_git_fixture_commits_without_automatic_maintenance(self) -> None:
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            git, env = init_git_fixture(repo)
            trace = repo / ".git" / "events.json"
            env["GIT_TRACE2_EVENT"] = str(trace.resolve())
            self.assertEqual("false", git("config", "--bool", "--get", "maintenance.auto"))
            self.assertEqual("0", git("config", "--int", "--get", "gc.auto"))
            git("commit", "--quiet", "--allow-empty", "-m", "fixture")
            events = [json.loads(line) for line in trace.read_text(encoding="utf-8").splitlines()]
            self.assertTrue(any(e["event"] == "cmd_name" and e["name"] == "commit" for e in events))
            for event in events:
                if event["event"] == "child_start":
                    self.assertNotIn("maintenance", event["argv"])

    def _job_block(self, path: str, job: str) -> str:
        import re

        text = (ROOT / path).read_text(encoding="utf-8")
        start = text.index(f"\n  {job}:")
        rest = text[start + 1:]
        match = re.search(r"\n  (?=\S)", rest[5:])
        return rest if match is None else rest[: match.start() + 5]

    def _product_path_selection(
        self, path: str, *, event: str = "merge_group", change: str = "modify",
        lane: str = "", trees_only: bool = False,
    ) -> dict[str, str]:
        """Execute the workflow's actual detector over one real Git change."""
        import tempfile
        import textwrap

        text = (ROOT / ".github/workflows/product-proof.yml").read_text(encoding="utf-8")
        paths = text.split("  STABLE_PRODUCT_PATHS: |\n", 1)[1].split("\nconcurrency:", 1)[0]
        block = self._job_block(".github/workflows/product-proof.yml", "detect-stable-product-paths")
        detector = textwrap.dedent(block.split("        run: |\n", 1)[1])
        with tempfile.TemporaryDirectory(prefix="adze-required-detector-") as directory:
            repo = Path(directory) / "repo"
            repo.mkdir()
            git, env = init_git_fixture(repo)
            source = repo / path
            source.parent.mkdir(parents=True, exist_ok=True)
            source.write_text("before\n", encoding="utf-8")
            git("add", ".")
            git("commit", "--quiet", "-m", "base")
            base = git("rev-parse", "HEAD")
            if change == "modify":
                source.write_text("after\n", encoding="utf-8")
            elif change == "delete":
                source.unlink()
            elif change == "rename":
                destination = repo / "docs/retired-source.txt"
                destination.parent.mkdir(parents=True, exist_ok=True)
                git("mv", path, "docs/retired-source.txt")
            else:
                self.fail(f"unsupported fixture change: {change}")
            git("add", "-A")
            git("commit", "--quiet", "-m", f"{change} {path}")
            head = git("rev-parse", "HEAD")
            detector_repo = repo
            if trees_only:
                fixture = runpy.run_path(str(ROOT / "scripts/fixtures/product-path-history.py"))
                detector_repo = Path(directory) / "history"
                types = fixture["copy_tree_history"](repo, detector_repo, env, base, head)
                self.assertEqual({"commit", "tree"}, types)
            output = Path(directory) / "outputs"
            result = subprocess.run(
                ["bash", "-euo", "pipefail", "-c", detector], cwd=detector_repo,
                env={**env, "EVENT_NAME": event, "PRODUCT_LANE": lane,
                     "MERGE_GROUP_BASE_SHA": base if event == "merge_group" else "unused-base",
                     "MERGE_GROUP_HEAD_SHA": head if event == "merge_group" else "unused-head",
                     "PR_BASE_SHA": base if event == "pull_request" else "unused-base",
                     "PR_HEAD_SHA": head if event == "pull_request" else "unused-head",
                     "STABLE_PRODUCT_PATHS": textwrap.dedent(paths), "GITHUB_OUTPUT": str(output)},
                capture_output=True, text=True,
            )
            self.assertEqual(0, result.returncode, result.stdout + result.stderr)
            return dict(line.split("=", 1) for line in output.read_text(encoding="utf-8").splitlines())

    def test_product_detector_checkout_keeps_history_and_filters_blobs(self) -> None:
        block = self._job_block(".github/workflows/product-proof.yml", "detect-stable-product-paths")
        checkout = block.split("      - uses: actions/checkout@", 1)[1].split("\n      - ", 1)[0]
        self.assertRegex(checkout, r"(?m)^          fetch-depth: 0$")
        self.assertRegex(checkout, r"(?m)^          filter: blob:none$")

    def test_detector_needs_no_historical_blobs(self) -> None:
        for event in ("merge_group", "pull_request"):
            for path, change in (
                ("docs/how-to/upgrade-a-parser.md", "rename"),
                ("cli/tests/cli_test.rs", "delete"),
                ("runtime/src/lib.rs", "modify"),
                ("docs/unrelated.md", "modify"),
            ):
                with self.subTest(event=event, path=path, change=change):
                    result = self._product_path_selection(
                        path, event=event, change=change, trees_only=True,
                    )
                    ordinary = self._product_path_selection(path, event=event, change=change)
                    self.assertEqual(ordinary, result)

    def test_shared_guard_and_regressions_select_stable_product_lane(self) -> None:
        paths = (
            "scripts/lib/required-test-output.sh",
            "scripts/test_required_test_output.py",
        )
        for event in ("merge_group", "pull_request"):
            for change in ("modify", "delete"):
                for path in paths:
                    with self.subTest(event=event, change=change, path=path):
                        result = self._product_path_selection(path, event=event, change=change)
                        self.assertEqual("true", result["run_stable"])
                        self.assertEqual(f"stable_surface:{path}", result["reason"])

    def test_preserved_upgrade_is_selected_for_its_own_merge_group(self) -> None:
        for path in ("xtask/tests/consumer_upgrade.rs", "docs/how-to/upgrade-a-parser.md"):
            for change in ("modify", "delete", "rename"):
                result = self._product_path_selection(path, change=change)
                self.assertEqual("true", result["run_stable"])
                self.assertEqual("true", result["run_upgrade"])
            admission = self._product_path_selection(path, event="pull_request")
            self.assertEqual("false", admission["run_upgrade"])
        ordinary = self._product_path_selection("runtime/src/lib.rs")
        self.assertEqual("true", ordinary["run_stable"])
        self.assertEqual("false", ordinary["run_upgrade"])
        for event in ("workflow_dispatch", "schedule", "merge_group"):
            other = self._product_path_selection("docs/unrelated.md", event=event)
            self.assertEqual("false", other["run_upgrade"])

    def test_manual_upgrade_selects_the_existing_native_steps_only_on_request(self) -> None:
        selection = "stable-with-upgrade"
        for event, lane, expected in (
            ("workflow_dispatch", selection, "true"),
            ("workflow_dispatch", "stable", "false"),
            ("workflow_dispatch", "all", "false"),
            ("schedule", selection, "false"),
            ("merge_group", selection, "false"),
            ("pull_request", selection, "false"),
        ):
            with self.subTest(event=event, lane=lane):
                result = self._product_path_selection("docs/unrelated.md", event=event, lane=lane)
                self.assertEqual(expected, result["run_upgrade"])
                if event in ("workflow_dispatch", "schedule"):
                    self.assertEqual("true", result["run_stable"])

        path = ".github/workflows/product-proof.yml"
        dispatch = (ROOT / path).read_text(encoding="utf-8").split("  schedule:", 1)[0]
        self.assertIn("default: stable\n", dispatch)
        self.assertIn("          - stable-with-upgrade\n", dispatch)
        aggregate = self._job_block(path, "product-proof-result")
        for block in (self._job_block(path, "detect-stable-product-paths"), aggregate):
            self.assertIn("PRODUCT_LANE: ${{ inputs.lane }}", block)
        for os_name, job in (("LINUX", "ci-product-stable"), ("WINDOWS", "ci-product-windows")):
            native = self._job_block(path, job)
            self.assertIn("upgrade_result: ${{ steps.upgrade.outcome }}", native)
            self.assertIn("upgrade_attempt: ${{ github.run_attempt }}", native)
            self.assertIn(os_name + "_UPGRADE_ATTEMPT: ${{ needs." + job + ".outputs.upgrade_attempt }}", aggregate)
            self.assertIn(os_name + "_UPGRADE: ${{ needs." + job + ".outputs.upgrade_result }}", aggregate)

    def test_preserved_upgrade_runs_same_fixture_on_both_hosts(self) -> None:
        import re

        path = ".github/workflows/product-proof.yml"
        workflow = (ROOT / path).read_text(encoding="utf-8")
        source = (ROOT / "xtask/tests/consumer_upgrade.rs").read_text(encoding="utf-8")
        prior = re.search(r'const PRIOR: &str = "([0-9a-f]{40})";', source).group(1)
        self.assertIn(f"UPGRADE_BASE: {prior}", workflow)
        self.assertIn("run_upgrade: ${{ steps.detect.outputs.run_upgrade }}", workflow)
        for job in ("ci-product-stable", "ci-product-windows"):
            block = self._job_block(path, job)
            self.assertIn("if: needs.detect-stable-product-paths.outputs.run_upgrade == 'true'", block)
            self.assertIn("ADZE_UPGRADE_HEAD: ${{ github.sha }}", block)
            self.assertIn("--test consumer_upgrade -- --ignored --exact preserved_consumer_upgrade", block)
            self.assertIn("${{ runner.temp }}/consumer-upgrade/attempt-*", block)

    def test_static_runner_contract_inputs_select_product_qualification(self) -> None:
        paths = (
            "cli/Cargo.toml",
            "cli/README.md",
            "cli/src/main.rs",
            "cli/src/command_tests.rs",
            "cli/src/runner_warden.rs",
            "cli/tests/cli_test.rs",
            "cli/tests/doctor_cli.rs",
            "cli/tests/doctor_report.rs",
            "cli/tests/first_hour_journey.rs",
            "cli/tests/build_watch.rs",
            "cli/tests/grammar_diagnostics.rs",
            "cli/tests/grammar_docs.rs",
            "cli/tests/leaf_diagnostics.rs",
            "cli/tests/fixtures/doctor_probe.rs",
            "cli/tests/runner_output_contract.rs",
            "cli/tests/runner_process_contract.rs",
            "cli/tests/runner_linux_signal_contract.rs",
            "cli/tests/runner_warden_contract.rs",
            "cli/tests/runner_protocol_contract.rs",
            "cli/tests/runner_cache_process_contract.rs",
            "cli/tests/runner_windows_process_contract.rs",
            "cli/tests/runner_windows_output_contract.rs",
            "cli/tests/runner_windows_protocol_contract.rs",
            "cli/tests/fixtures/windows_runner_fixture.rs",
            "cli/tests/support/runner_payload_contract.rs",
            "cli/tests/support/windows_fixture.rs",
            "cli/tests/support/windows_output.rs",
        )
        for event in ("merge_group", "pull_request"):
            for change in ("modify", "delete", "rename"):
                for path in paths:
                    with self.subTest(event=event, change=change, path=path):
                        result = self._product_path_selection(path, event=event, change=change)
                        self.assertEqual("true", result["run_stable"])
                        self.assertEqual(f"stable_surface:{path}", result["reason"])

    def test_portable_guard_and_evaluator_changes_select_product_qualification(self) -> None:
        paths = (
            "scripts/run-required-test.py",
            "scripts/required-test-suites.json",
            "scripts/test_run_required_test.py",
            "scripts/check-linux-signal-regression.py",
            "scripts/test_linux_signal_regression.py",
            "scripts/fixtures/linux-signal/reviewed-source.json",
            "scripts/fixtures/linux-signal/legacy-load-red.patch",
            "scripts/evaluate-required-result.py",
            "scripts/test_evaluate_required_result.py",
        )
        for event in ("merge_group", "pull_request"):
            for change in ("modify", "delete", "rename"):
                for path in paths:
                    with self.subTest(event=event, change=change, path=path):
                        result = self._product_path_selection(path, event=event, change=change)
                        self.assertEqual("true", result["run_stable"])
                        self.assertEqual(f"stable_surface:{path}", result["reason"])

    def test_shared_build_inputs_select_stable_product_lane(self) -> None:
        # Recorded #1027 omissions: dependencies and workspace build inputs
        # affect generated product canaries even without a runtime/ change.
        paths = (
            "common/src/lib.rs",
            "crates/common-type-ops-core/src/lib.rs",
            "crates/linecol-core/src/lib.rs",
            "crates/parsetable-metadata/src/lib.rs",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".cargo/config.toml",
        )
        for event in ("merge_group", "pull_request"):
            for change in ("modify", "delete"):
                for path in paths:
                    with self.subTest(event=event, change=change, path=path):
                        result = self._product_path_selection(path, event=event, change=change)
                        self.assertEqual("true", result["run_stable"])
                        self.assertEqual(f"stable_surface:{path}", result["reason"])

    def test_manual_golden_checks_use_declared_hosts_and_both_languages(self) -> None:
        import tomllib

        path = ".github/workflows/golden-tests.yml"
        workflow = (ROOT / path).read_text(encoding="utf-8")
        policy = tomllib.loads((ROOT / "policy/ci-lane-whitelist.toml").read_text(encoding="utf-8"))
        lanes = {row["job"]: row for row in policy["lane"] if row["workflow"] == path}
        self.assertEqual({"paths", "golden-tests"}, set(lanes))
        self.assertEqual("  workflow_dispatch:", workflow.split("\non:\n", 1)[1].split("\n\n", 1)[0])
        for job, row in lanes.items():
            self.assertEqual(["workflow_dispatch"], row["allowed_triggers"])
            self.assertEqual("ubuntu_latest", row["runner"])
            self.assertIn("runs-on: ubuntu-latest", self._job_block(path, job))
        self.assertIn("permissions:\n  contents: read\n", workflow)
        matrix = self._job_block(path, "golden-tests")
        self.assertIn("fail-fast: false", matrix)
        self.assertIn("language: [python, javascript]", matrix)
        self.assertIn("golden-tests/references.py --check ${{ matrix.language }}", matrix)
        self.assertIn("golden-tests/expected/minimal_json_grammar.node_types*.json", matrix)

    def test_manual_golden_summary_preserves_failures_and_exposes_skips(self) -> None:
        import tempfile
        import textwrap

        job = self._job_block(".github/workflows/golden-tests.yml", "golden-tests")
        step = job.split("    - name: Run golden tests\n", 1)[1].split("      env:", 1)[0]
        script = textwrap.dedent(step.split("      run: |\n", 1)[1])
        script = script.replace("${{ matrix.language }}", "python")
        # Exercise the actual pipeline, including a failed Cargo process with
        # a complete-looking summary. Do not compile grammars in this test.
        stub = """
        cargo() {
            [[ ! -v UPDATE_GOLDEN ]] || return 97
            [[ "$*" == "test --locked -p adze-golden-tests --features python-grammar -- --nocapture --test-threads=1" ]] || return 98
            printf '%s\\n' "$FAKE_LOG" >&2
            return "$CARGO_STATUS"
        }
        """
        good = "GOLDEN SUMMARY compared=3 parse_failed=2 missing_expected=1"
        with tempfile.TemporaryDirectory(prefix="golden report ") as tmp:
            for status, log, ok in (
                (0, good, True), (0, "test disposition_summary ... " + good, True),
                (42, good, False), (0, "", False),
                (0, good + "\n" + good, False), (0, good + " " + good, False),
                (0, good.replace("=3", "=0"), False), (0, good.replace("=2", "=?"), False),
            ):
                with self.subTest(status=status, log=log):
                    summary = Path(tmp) / "job summary"
                    summary.write_text("", encoding="utf-8")
                    result = subprocess.run(
                        ["bash", "-c", stub + script], cwd=ROOT, capture_output=True, text=True,
                        env={**os.environ, "RUNNER_TEMP": tmp, "GITHUB_STEP_SUMMARY": str(summary),
                             "UPDATE_GOLDEN": "1", "FAKE_LOG": log, "CARGO_STATUS": str(status)},
                    )
                    self.assertEqual(ok, result.returncode == 0, result.stderr)
                    report = summary.read_text(encoding="utf-8")
                    if ok:
                        self.assertIn("3 parsed with a saved digest", report)
                        self.assertIn("2 failed to parse", report)
                        self.assertIn("1 parsed without a digest", report)
                    else:
                        self.assertEqual("", report)

    def test_manual_package_proof_rechecks_before_upload(self) -> None:
        import tempfile
        import textwrap

        path = ".github/workflows/package-wide-proof.yml"
        workflow = (ROOT / path).read_text(encoding="utf-8")
        self.assertEqual("workflow_dispatch:", workflow.split("\non:\n")[1].split("\n\n")[0].strip())
        self.assertIn("permissions:\n  contents: read\n\n", workflow)
        job = self._job_block(path, "package-wide-proof")
        setup, tail = job.split("        id: proof\n")
        self.assertIn("ref: ${{ github.sha }}", setup)
        self.assertIn("persist-credentials: false", setup)
        self.assertIn("cargo fetch --locked\n", setup)
        self.assertIn("cargo fetch --locked --manifest-path example/Cargo.toml", setup)
        step, show_log, upload = tail.split("      - name: ")
        self.assertTrue(show_log.startswith("Show the end of the failing command's log\n"))
        self.assertTrue(upload.startswith("Upload package-wide evidence\n"))
        self.assertIn('CARGO_NET_OFFLINE: "true"', step)
        self.assertNotIn("continue-on-error", job)
        self.assertIn("steps.proof.outcome", upload)
        self.assertIn("if-no-files-found: error", upload)
        self.assertEqual([
            "${{ runner.temp }}/package-wide/" + name
            for name in ("SHA256SUMS", "*/proof-receipt.json", "*/raw-output.log")
        ], [line.strip() for line in upload.split("          path: |\n")[1].splitlines()])

        # Exercise the actual shell. A valid-looking final output cannot erase
        # a failed test run, unsuccessful readback or damaged receipt.
        script = textwrap.dedent(step.split("        run: |\n")[1])
        fake = """\
            #!/usr/bin/env bash
            set -euo pipefail
            test "$*" = "build --locked -p xtask --bin xtask"
            if [[ $FAIL == build ]]; then git switch --quiet --detach "$OTHER"; fi
            mkdir -p "$CARGO_TARGET_DIR/debug"
            cat > "$CARGO_TARGET_DIR/debug/xtask" <<'END'
            #!/usr/bin/env bash
            set -euo pipefail
            test "${*:1:5}" = "proof package-wide --group all --out"
            test "$6" = "$RUNNER_TEMP/package-wide"
            if [[ $# == 6 ]]; then
              echo run >> "$RUNNER_TEMP/calls"
              mkdir -p "$6"/{00..29}
              cd "$6"
              digest=$(echo sample | sha256sum)
              for i in {00..29}; do
                echo sample > "$i/raw-output.log"
                sha="$GITHUB_SHA"
                if [[ $FAIL == stale && $i == 29 ]]; then sha="$OTHER"; fi
                if [[ $FAIL == empty && $i == 29 ]]; then
                  : > "$i/raw-output.log"
                  digest=$(sha256sum "$i/raw-output.log")
                fi
                printf '{"source_tree":"%s (clean)","raw_output_sha256":"%s"}\\n' \\
                    "$sha" "${digest%% *}" > "$i/proof-receipt.json"
              done
              sha256sum */proof-receipt.json > SHA256SUMS
              if [[ $FAIL == run ]]; then exit 7; fi
            else
              test "$7" = --check
              echo check >> "$RUNNER_TEMP/calls"
              if [[ $FAIL == check ]]; then exit 8; fi
              if [[ $FAIL == moved ]]; then git switch --quiet --detach "$OTHER"; fi
              if [[ $FAIL == log ]]; then mv "$6/00/raw-output.log" missing; fi
              if [[ $FAIL == damaged ]]; then echo damaged > "$6/29/raw-output.log"; fi
              if [[ $FAIL == short ]]; then
                head -n 29 "$6/SHA256SUMS" > short
                mv short "$6/SHA256SUMS"
              fi
              if [[ $FAIL == changed ]]; then echo >> "$6/29/proof-receipt.json"; fi
            fi
            END
            chmod +x "$CARGO_TARGET_DIR/debug/xtask"
        """
        for failure in ("checkout", "build", "run", "check", "moved", "stale", "log", "damaged",
                        "empty", "short", "changed", ""):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp).resolve()
                git, env = init_git_fixture(root)
                git("commit", "--quiet", "--allow-empty", "-m", "other")
                other = git("rev-parse", "HEAD")
                git("commit", "--quiet", "--allow-empty", "-m", "subject")
                cargo = root / "cargo"
                cargo.write_text(textwrap.dedent(fake), encoding="utf-8")
                cargo.chmod(0o755)
                sha = "0" * 40 if failure == "checkout" else git("rev-parse", "HEAD").strip()
                result = subprocess.run(
                    ["bash", "-c", script], cwd=root, capture_output=True, text=True,
                    env={**env, "PATH": str(root) + os.pathsep + env["PATH"], "FAIL": failure,
                         "RUNNER_TEMP": str(root / "temp dir"), "GITHUB_SHA": sha, "OTHER": other},
                )
                self.assertEqual(result.returncode == 0, not failure, result.stderr)
                calls = root / "temp dir" / "calls"
                expected = {"checkout": [], "build": [], "run": ["run"]}.get(failure, ["run", "check"])
                observed = calls.read_text(encoding="utf-8").splitlines() if calls.exists() else []
                self.assertEqual(expected, observed)

        # Rows run out of number order: the newest log belongs to the failure.
        self.assertIn("failure() && steps.proof.outcome == 'failure'", show_log)
        script = "set -eo pipefail\n" + textwrap.dedent(show_log.split("        run: |\n")[1])
        for rows, shown in (((29, 5), "row 05"), ((), "")):
            with self.subTest(rows=rows), tempfile.TemporaryDirectory() as tmp:
                for age, row in enumerate(rows):
                    log = Path(tmp) / "package-wide" / f"{row:02}" / "raw-output.log"
                    log.parent.mkdir(parents=True)
                    log.write_text(f"row {row:02}\n", encoding="utf-8")
                    os.utime(log, (1000 + age, 1000 + age))
                result = subprocess.run(["bash", "-c", script], capture_output=True, text=True,
                                        env={**os.environ, "RUNNER_TEMP": tmp})
                self.assertEqual(0, result.returncode, result.stderr)
                self.assertEqual(shown, "\n".join(result.stdout.splitlines()[1:]))

    def test_manual_starter_timing_is_opt_in(self) -> None:
        path = ".github/workflows/local-release-receipt.yml"
        workflow = (ROOT / path).read_text(encoding="utf-8")
        inputs = workflow.split("      measure_starter:\n", 1)[1].split("      dry_run:", 1)[0]
        self.assertIn("        type: boolean", inputs)
        self.assertIn("        default: false", inputs)
        job = self._job_block(path, "local-release-receipt")
        step, upload = job.split("      - name: Upload starter observations", 1)
        selected = "(inputs.exercise_starter || inputs.measure_starter) && !inputs.dry_run"
        self.assertIn("if: ${{ " + selected + " }}\n        id: starter", job)
        self.assertIn("always() && " + selected + " && steps.starter.outputs.parent != ''", upload)
        self.assertIn("inputs.measure_starter && 'yes' || 'no'", step)
        self.assertNotIn("**", upload)
        for pattern in ("*/command.json", "*/stdout.bin", "*/stderr.bin", "rehearsal.json",
                        "timing/calc/Cargo.lock", "timing/calc/Cargo.toml", "timing/calc/build.rs",
                        "timing/calc/src/*.rs", "timing/calc/examples/*.rs"):
            self.assertIn("steps.starter.outputs.parent }}/check/" + pattern + "\n", upload)

    def test_starter_workflow_uses_the_selected_host_and_receipt(self) -> None:
        import contextlib
        import io
        import tempfile
        import textwrap
        from unittest import mock

        # Run the checked-in Python step with stand-ins for the package commands.
        path = ".github/workflows/local-release-receipt.yml"
        job = self._job_block(path, "local-release-receipt")
        step = job.split("        id: starter\n", 1)[1].split("      - name: Upload starter observations", 1)[0]
        script = compile(textwrap.dedent(step.split("        run: |\n", 1)[1]), path, "exec")
        for host, image in [("Linux", "ubuntu-latest"), ("Windows", "windows-2022")]:
            label = f"github-hosted-{image}-x64"
            for measure, observed in [("no", None), ("yes", label), ("yes", "wrong-host")]:
                with self.subTest(host=host, measure=measure, observed=observed), tempfile.TemporaryDirectory() as tmp:
                    parent = Path(tmp)
                    check = parent / "check"
                    if observed:
                        check.mkdir()
                        report = {"schema": "adze.starter-timing.v1", "advisory": True, "runner_class": observed,
                                  "builds": {k: {"wall_ns": 1_000_000} for k in ("cold", "warm", "edited")},
                                  "repeated_parse": {"median_ns": 7500}}
                        (check / "rehearsal.json").write_text(json.dumps({"timing": report}), encoding="utf-8")
                    env = {"RUNNER_OS": host, "RUNNER_ARCH": "X64", "MEASURE_STARTER": measure,
                           "EVIDENCE_PARENT": "original receipt", "GITHUB_OUTPUT": str(parent / "output"),
                           "CANDIDATE_SHA": "a" * 40, "RUNNER_TEMP": tmp}
                    with (
                        mock.patch.dict(os.environ, env, clear=True),
                        mock.patch("tempfile.mkdtemp", return_value=tmp),
                        mock.patch("subprocess.run") as run,
                        contextlib.redirect_stdout(io.StringIO()),
                    ):
                        if observed == "wrong-host":
                            with self.assertRaisesRegex(SystemExit, "mismatched advisory"):
                                exec(script, {})
                        else:
                            exec(script, {})
                    python = [sys.executable, "-B"]
                    timing = ["--measure-starter", label] if measure == "yes" else []
                    run.assert_called_with(
                        [*python, "scripts/check-installed-starter.py", "--from-local-receipt", "original receipt",
                         "--with-config-dsl", *timing, "--candidate", "a" * 40,
                         "--vendor", parent / "packages/vendor", "--output", check],
                        check=True,
                    )
                    controls = mock.call([*python, "scripts/test_installed_timing.py", "-v"], check=True)
                    self.assertEqual(int(measure == "yes"), run.call_args_list.count(controls))

    def test_local_release_provenance_inputs_select_product_qualification(self) -> None:
        paths = (
            "scripts/check_local_release_predicates.py",
            "scripts/test_local_release_archive.py",
            "xtask/Cargo.toml",
            "xtask/src/main.rs",
            "xtask/src/executed_proof.rs",
            "xtask/src/policy.rs",
            "xtask/src/local_registry.rs",
            "xtask/src/local_registry_starter.rs",
            "xtask/src/local_registry_starter_inputs.rs",
            "xtask/src/local_registry_starter_tests.rs",
            "xtask/src/local_registry_provenance.rs",
            "xtask/src/local_registry_provenance_tests.rs",
            "xtask/src/local_registry_lock_fixture.rs",
            "xtask/src/local_registry_install_lock.rs",
            "xtask/src/local_registry_install_build.rs",
            "xtask/src/local_registry_starter_resolution.rs",
            "xtask/src/local_release_archive.py",
            "xtask/src/local_release_install.rs",
            "xtask/src/local_release_predicates.rs",
            "xtask/src/local_release_predicates_tests.rs",
            "xtask/src/local_release_receipt.rs",
            "xtask/src/local_release_capture.rs",
            "xtask/src/local_release_command.rs",
            "xtask/tests/local_release_command_contract.rs",
            "xtask/src/release_graph.rs",
            "policy/release-graph.toml",
            "policy/package-boundary.toml",
            ".github/workflows/local-release-receipt.yml",
        )
        for event in ("merge_group", "pull_request"):
            for change in ("modify", "delete", "rename"):
                for path in paths:
                    with self.subTest(event=event, change=change, path=path):
                        result = self._product_path_selection(path, event=event, change=change)
                        self.assertEqual("true", result["run_stable"])
                        self.assertEqual(f"stable_surface:{path}", result["reason"])

    def test_installed_image_module_alone_selects_product_qualification(self) -> None:
        path = "xtask/src/local_registry_installed_image.rs"
        for event in ("merge_group", "pull_request"):
            for change in ("modify", "delete", "rename"):
                with self.subTest(event=event, change=change):
                    result = self._product_path_selection(path, event=event, change=change)
                    self.assertEqual("true", result["run_stable"])
                    self.assertEqual(f"stable_surface:{path}", result["reason"])

    def test_local_release_controls_remain_small_guarded_selected_proof(self) -> None:
        block = self._job_block(".github/workflows/product-proof.yml", "ci-product-stable")
        self.assertIn("outputs.run_stable == 'true' && github.event_name != 'pull_request'", block)
        for selector in ("local_release_install::", "local_release_receipt::"):
            self.assertIn(f"cargo test --locked -p xtask --bin xtask {selector} -- --nocapture", block)
        self.assertIn('required_test_output "$output" "$label"', block)
        self.assertIn("python3 scripts/test_local_release_archive.py", block)
        self.assertNotIn("verify-local-release-install", block)
        self.assertNotIn("continue-on-error", block)

    def test_release_predicates_require_every_named_pass_and_exact_count(self) -> None:
        source = ROOT / "xtask/src/local_release_predicates_tests.rs"
        names = re.findall(r"^fn (test_[a-z0-9_]+)\(", source.read_text(encoding="utf-8"), re.M)
        self.assertEqual(26, len(names))
        lines = [f"test local_release_predicates::tests::{name} ... ok" for name in names]
        summary = ("test result: ok. 26 passed; 0 failed; 0 ignored; 0 measured; "
                   "287 filtered out; finished in 3.25s")
        checker = ROOT / "scripts/check_local_release_predicates.py"

        def accepted(output: list[str]) -> bool:
            return subprocess.run(
                [sys.executable, str(checker)], input="\r\n".join(output) + "\r\n",
                text=True, capture_output=True, check=False,
            ).returncode == 0

        self.assertTrue(accepted([*lines, summary]))
        for index, name in enumerate(names):
            with self.subTest(missing=name):
                changed = lines.copy()
                changed[index] = lines[(index + 1) % len(lines)]
                self.assertFalse(accepted([*changed, summary]))
        self.assertFalse(accepted([*lines, "test unrelated ... ok", summary]))
        self.assertFalse(accepted([*lines, summary, summary]))
        self.assertFalse(accepted(lines))
        self.assertFalse(accepted([*lines, summary.replace("26 passed", "25 passed")]))
        self.assertFalse(accepted([*lines, summary.replace("0 ignored", "1 ignored")]))

    def test_linux_requires_every_release_predicate(self) -> None:
        linux = self._job_block(".github/workflows/product-proof.yml", "ci-product-stable")
        self.assertIn(
            "run_release_contract 'package-first qualification predicates' "
            "cargo test --locked -p xtask --bin xtask local_release_predicates::tests:: "
            "-- --format pretty --test-threads=1\n"
            '          python3 scripts/check_local_release_predicates.py <<< "$release_output"',
            linux,
        )

    def test_linux_requires_every_native_capture_boundary_once(self) -> None:
        linux = self._job_block(".github/workflows/product-proof.yml", "ci-product-stable")
        self.assertEqual(1, linux.count('require_linux_capture "$release_output"'))
        guard = linux.split("require_linux_capture() {", 1)[1].split("\n          }", 1)[0]
        script = 'set -euo pipefail\nrequire_linux_capture() {' + guard + '\n}\nrequire_linux_capture "$1"'
        names = (
            "test_capture_accepts_exact_byte_limits_and_preserves_nonzero_exit",
            "test_capture_limits_each_pipe_before_the_writer_finishes",
            "test_capture_deadline_interrupts_a_silent_writer",
            "test_capture_drain_preserves_leader_exit_when_a_descendant_holds_the_pipe",
            "test_capture_keeps_both_the_limit_and_recording_failure",
            "test_capture_records_cancellation_before_relay",
        )
        passes = [f"test local_registry::starter::tests::bounds::{name} ... ok" for name in names]
        passes.append("test local_registry::starter::tests::"
                      "test_run_with_prior_install_init_journals_writes_single_multi_journal_receipt ... ok")
        passes.append("test local_registry::tests::"
                      "test_starter_rejects_an_unrelated_registry_before_journaling ... ok")
        passes.extend(f"test {name} ... ok" for name in STAGED_INSTALL_CASES)

        def accepted(lines: list[str]) -> bool:
            output = "\n".join([*lines, "test unrelated ... ok", f"test result: ok. {len(lines)+1} passed; 0 failed;"])
            return subprocess.run(
                ["bash", "-c", script, "guard", output], capture_output=True, check=False
            ).returncode == 0

        self.assertTrue(accepted(passes))
        for case in passes:
            with self.subTest(case=case):
                self.assertFalse(accepted([line for line in passes if line != case]))
                self.assertFalse(accepted([*passes, case]))

    def test_windows_starter_inventory_keeps_capture_and_receipt_controls(self) -> None:
        inventory = json.loads((ROOT / "scripts/required-test-suites.json").read_bytes())
        names = (
            "bounds::test_capture_accepts_exact_byte_limits_and_preserves_nonzero_exit",
            "bounds::test_capture_limits_each_pipe_before_the_writer_finishes",
            "bounds::test_capture_deadline_interrupts_a_silent_writer",
            "bounds::test_capture_drain_preserves_leader_exit_when_a_descendant_holds_the_pipe",
            "bounds::test_capture_keeps_both_the_limit_and_recording_failure",
            "test_windows_high_bit_status_is_retained_not_a_parser_refusal",
            "test_whole_run_receipt_binds_non_utf8_and_natural_status_across_operations",
            "test_whole_run_receipt_rejects_tamper_and_duplicate",
            "test_run_with_prior_install_init_journals_writes_single_multi_journal_receipt",
            "receipt::starter_evidence_accepts_lf_and_crlf",
            "receipt::starter_evidence_requires_the_complete_ordered_plan",
            "receipt::starter_evidence_requires_the_three_generated_tests_in_one_successful_run",
            "receipt::starter_evidence_rejects_wrong_values_and_extra_parse_results",
            "receipt::starter_evidence_rejects_unrelated_failures_and_prefix_success",
        )
        for name in names:
            full_name = f"local_registry::starter::tests::{name}"
            self.assertEqual(1, inventory["windows-starter"].count(full_name), full_name)

    def test_release_command_journal_has_independent_native_target_selection(self) -> None:
        path = ".github/workflows/product-proof.yml"
        linux = self._job_block(path, "ci-product-stable")
        windows = self._job_block(path, "ci-product-windows")
        self.assertIn("cargo clippy --locked -p xtask --bin xtask --tests -- -D warnings", linux)
        self.assertIn(
            "run_release_contract 'Linux release command journal data' "
            "cargo test --locked -p xtask --test local_release_command_contract -- --nocapture",
            linux,
        )
        self.assertIn(
            "run: cargo clippy --locked -p xtask --target x86_64-pc-windows-msvc "
            "--test local_release_command_contract -- -D warnings",
            windows,
        )
        expected = (
            'run: python scripts/run-required-test.py --label "Windows release command journal data" '
            "-- cargo test --locked -p xtask --target x86_64-pc-windows-msvc "
            "--test local_release_command_contract -- --nocapture"
        )
        self.assertIn(expected, windows)
        for block in (linux, windows):
            self.assertNotIn("--test local_release_command_contract -- --ignored", block)
            self.assertNotIn("continue-on-error", block)

    def test_runtime_change_selects_stable_product_lane(self) -> None:
        for event in ("merge_group", "pull_request"):
            with self.subTest(event=event):
                result = self._product_path_selection("runtime/src/lib.rs", event=event)
                self.assertEqual("true", result["run_stable"])
                self.assertEqual("stable_surface:runtime/src/lib.rs", result["reason"])

    def test_actual_cargo_lock_fixture_is_selected_and_retains_owned_artifacts(self) -> None:
        linux = self._job_block(".github/workflows/product-proof.yml", "ci-product-stable")
        windows = self._job_block(".github/workflows/product-proof.yml", "ci-product-windows")
        self.assertEqual(1, linux.count("cargo test --locked -p xtask --bin xtask local_registry:: -- --format pretty"))
        self.assertIn("cargo clippy --locked -p xtask --bin xtask --tests -- -D warnings", linux)
        target = (
            "local_registry::provenance::tests::lock_fixture::"
            "test_actual_transformed_packaged_lock_prefetch_and_offline_install"
        )
        self.assertEqual(1, windows.count(
            'run: python scripts/run-required-test.py --label "Windows Cargo lock and offline install assumptions" '
            "-- cargo test --locked -p xtask --target x86_64-pc-windows-msvc "
            f"--bin xtask {target} -- --exact --nocapture"
        ))
        self.assertIn(
            "cargo clippy --locked -p xtask --target x86_64-pc-windows-msvc --bin xtask --tests -- -D warnings",
            windows,
        )
        for platform, block in (("linux", linux), ("windows", windows)):
            with self.subTest(platform=platform):
                producer_id = f"{platform}_lock_assumption"
                self.assertIn(f"      - id: {producer_id}\n", block)
                marker = f"      - name: Retain {platform.title()} Cargo lock assumption artifacts\n"
                self.assertEqual(1, block.count(marker))
                upload = block.split(marker, 1)[1].split("\n      - ", 1)[0]
                # Retain only when the producing test actually ran: a skipped
                # producer (earlier step failure) must not fail with no files,
                # while a ran producer keeps if-no-files-found: error below.
                self.assertIn(
                    f"if: always() && steps.{producer_id}.outcome != 'skipped'", upload
                )
                self.assertIn("uses: actions/upload-artifact@v7.0.0", upload)
                self.assertIn("path: ${{ runner.temp }}/adze-lock-fixture-*", upload)
                self.assertIn("include-hidden-files: true", upload)
                self.assertIn("if-no-files-found: error", upload)
                self.assertNotIn("continue-on-error", block)
                self.assertNotIn("verify-local-release-install", block)

    def test_unrelated_paths_do_not_select_stable_product_lane(self) -> None:
        for event in ("merge_group", "pull_request"):
            for path in ("docs/research/fixture.md", "playground/assets/fixture.txt"):
                with self.subTest(event=event, path=path):
                    result = self._product_path_selection(path, event=event)
                    self.assertEqual("false", result["run_stable"])
                    self.assertEqual("no_stable_product_surface_changed", result["reason"])

    def test_renamed_stable_path_outside_allowlist_selects_stable_product_lane(self) -> None:
        for event in ("merge_group", "pull_request"):
            with self.subTest(event=event):
                result = self._product_path_selection("runtime/src/lib.rs", event=event, change="rename")
                self.assertEqual("true", result["run_stable"])
                self.assertEqual("stable_surface:runtime/src/lib.rs", result["reason"])

    def test_contract_tests_run_before_product_path_selection(self) -> None:
        block = self._job_block(".github/workflows/product-proof.yml", "detect-stable-product-paths")
        command = "run: python3 scripts/test_evaluate_required_result.py"
        self.assertIn(command, block)
        self.assertLess(block.index(command), block.index("- id: detect"))

    def test_supported_proof_parts_cover_every_package_once(self) -> None:
        block = self._job_block(".github/workflows/em-ci-routed-rust.yml", "supported-proof")
        parts = re.search(r"^        part: \[(.*)\]$", block, re.M).group(1).split(", ")
        self.assertEqual(["checks", "tests-tool", "tests-core", "tests-features"], parts)
        self.assertIn("SUPPORTED_PROOF_PART: ${{ matrix.part }}\n        run: just ci-supported\n", block)
        unknown = subprocess.run(
            ["bash", "scripts/ci-supported.sh"], cwd=ROOT, capture_output=True, text=True,
            env={**os.environ, "SUPPORTED_PROOF_PART": "tests-other"})
        self.assertEqual((2, "Unknown SUPPORTED_PROOF_PART: tests-other\n"),
                         (unknown.returncode, unknown.stderr))

        script = (ROOT / "scripts/ci-supported.sh").read_text(encoding="utf-8")
        packages = re.findall(r"^  -p (\S+)$", script, re.M)
        self.assertIn("adze-tool", packages)
        runner = "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER"
        shard = ROOT / "scripts/lib/run-test-shard.sh"

        def run(part: str, package: str) -> subprocess.CompletedProcess[str]:
            # The stand-in test binary reports what a nested Cargo would see.
            return subprocess.run(
                [shard, "bash", "-c", f'echo "ran ${{ADZE_TEST_SHARD-unset}} ${{{runner}-unset}} $1"; exit 7', "_", "--quiet"],
                env={**os.environ, "ADZE_TEST_SHARD": part, "CARGO_PKG_NAME": package, runner: str(shard)},
                capture_output=True, text=True)

        for package in [*packages, "a-package-added-later"]:
            with self.subTest(package=package):
                results = [run(part, package) for part in ("tests-tool", "tests-core")]
                self.assertEqual([0, 7], sorted(result.returncode for result in results))
                ran = next(result for result in results if result.returncode == 7)
                self.assertEqual("ran unset unset --quiet\n", ran.stdout)
        self.assertEqual(2, run("tests-other", "adze").returncode)

    def test_every_core_test_file_executes_or_names_the_run_that_does(self) -> None:
        import tempfile
        import tomllib

        script = (ROOT / "scripts/ci-supported.sh").read_text(encoding="utf-8")
        paths = re.search(r"^supported_crate_paths=\((.*?)^\)", script, re.M | re.S).group(1).split()
        text = (ROOT / "scripts/lib/feature-gated-tests.txt").read_text(encoding="utf-8")
        rows = [tuple(line.split()) for line in text.splitlines() if line and not line.startswith("#")]
        self.assertEqual(sorted(set(rows)), rows)
        listed = {(package, name): run for package, name, run in rows}
        self.assertEqual(len(rows), len(listed))
        for run in set(listed.values()) - {"none"}:
            self.assertIn(f"  run_listed_tests {run} ", script)

        existing = set()
        for path in paths:
            manifest = tomllib.loads((ROOT / path / "Cargo.toml").read_text(encoding="utf-8"))
            package = manifest["package"]["name"]
            existing |= {(package, file.stem) for file in (ROOT / path / "tests").glob("*.rs")}
            # Cargo leaves these targets out without a message.
            for target in manifest.get("test", []):
                if target.get("required-features"):
                    self.assertIn((package, target["name"]), listed)
        self.assertEqual(set(), set(listed) - existing)

        # The runner judges each file by what it executed.
        with tempfile.TemporaryDirectory() as directory:
            tests = Path(directory, "tests")
            tests.mkdir()
            for name in ("dynamic_precedence", "common", "written_later"):
                (tests / f"{name}.rs").touch()

            def run(part: str, name: str, passed: int, group: str = "all-features") -> int:
                binary = Path(directory, f"{name}-0123456789abcdef")
                binary.write_text(
                    f"#!/bin/sh\necho 'test result: ok. {passed} passed; 0 failed; 0 ignored;'\n", encoding="utf-8")
                binary.chmod(0o755)
                result = subprocess.run(
                    [ROOT / "scripts/lib/run-test-shard.sh", binary], cwd=directory, capture_output=True, text=True,
                    env={**os.environ, "ADZE_TEST_SHARD": part, "ADZE_TEST_RUN": group, "CARGO_PKG_NAME": "adze"})
                self.assertEqual(part == "tests-features" and name == "written_later" or group == "other",
                                 "Not in shard" in result.stdout)
                return result.returncode

            self.assertEqual(0, run("tests-core", "written_later", 3))
            self.assertEqual(1, run("tests-core", "written_later", 0))
            self.assertEqual(0, run("tests-core", "dynamic_precedence", 0))
            self.assertEqual(0, run("tests-core", "adze", 0))
            self.assertEqual(0, run("tests-features", "dynamic_precedence", 3))
            self.assertEqual(1, run("tests-features", "dynamic_precedence", 0))
            self.assertEqual(0, run("tests-features", "dynamic_precedence", 0, "other"))
            self.assertEqual(0, run("tests-features", "written_later", 0))

    def test_config_edit_affected_group_runs_exact_offline_journey(self) -> None:
        import json
        import shutil
        import tempfile

        driver = "scripts/check-config-edit-journey.sh"
        guard = "scripts/run-required-test.py"
        workflow = ".github/workflows/em-ci-routed-rust.yml"
        block = self._job_block(workflow, "supported-proof")
        wired = block.split("- name: Qualify the config-dsl edit journey for affected queue changes", 1)[1].split("- name:", 1)[0]
        for token in ("if: github.event_name == 'merge_group'", "github.event.merge_group.base_sha",
                      "github.event.merge_group.head_sha", f"run: bash {driver}"):
            self.assertIn(token, wired)
        sample = "samples/config-dsl/"
        manifest = sample + "Cargo.toml"
        lock = sample + "Cargo.lock"
        source = sample + "tests/support/edit_debug_contract.rs"
        fetch_args = ["fetch", "--locked", "--target", "host-tuple", "--manifest-path", manifest]
        test_args = ["test", "--locked", "--offline", "--manifest-path", manifest, "--test", "edit_debug",
                     "--", "--ignored", "--exact", "grammar_edit_break_repair", "--format", "pretty",
                     "--test-threads=1", "--color", "never"]
        # The real required-test guard parses the fake child's actual output.
        fake_cargo = """#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
args = sys.argv[1:]
with open("calls", "a") as log:
    print(json.dumps([args, os.environ.get("CARGO_NET_OFFLINE")]), file=log)
mode = os.environ["MODE"]
if args[0] == "fetch":
    if mode == "lockchanged": Path("samples/config-dsl/Cargo.lock").write_bytes(b"replacement")
    sys.exit(0)
if mode == "failed":
    print("nested-phase diagnostics")
    sys.exit(37)
print("running 1 test")
if mode != "empty":
    name = "another_test" if mode == "wrong" else "grammar_edit_break_repair"
    print(f"test {name} ... ok")
    if mode == "duplicate": print(f"test {name} ... ok")
    if mode in ("extra_test", "extra_row"): print("test unrelated ... ok")
passed = 0 if mode == "empty" else 2 if mode in ("extra_test", "extra_pass_count") else 1
ignored = int(mode == "extra_ignored")
measured = int(mode == "extra_measured")
summary = f"test result: ok. {passed} passed; 0 failed; {ignored} ignored; {measured} measured; 8 filtered out; finished in 0.00s"
print(summary)
if mode == "extra_summary": print(summary)
"""
        cases = [(path, "edit", "pass") for path in [
            manifest, lock, sample + "build.rs", sample + "src/lib.rs", source, driver, guard, workflow,
            "README.md", sample + "README.md",
        ]]
        cases += [(source, change, "pass") for change in ("delete", "rename_in", "rename_out")]
        cases += [(source, "edit", mode) for mode in (
            "empty", "wrong", "duplicate", "extra_test", "extra_row", "extra_pass_count",
            "extra_ignored", "extra_measured", "extra_summary", "failed", "lockchanged", "wrong_head",
        )]
        for path, change, mode in cases:
            with self.subTest(path=path, change=change, mode=mode), tempfile.TemporaryDirectory() as tmp:
                repo = Path(tmp)
                git, env = init_git_fixture(repo)
                for name in {guard, manifest, lock, "other.txt", path}:
                    dest = repo / name
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    if name == guard:
                        shutil.copyfile(ROOT / guard, dest)
                    elif change != "rename_in" or name != path:
                        dest.write_text("initial\n")
                git("add", ".")
                git("commit", "-qm", "before")
                base = git("rev-parse", "HEAD")
                dest = repo / path
                if change == "rename_in":
                    (repo / "other.txt").rename(dest)
                elif change == "rename_out":
                    dest.rename(repo / "moved.txt")
                elif change == "delete":
                    dest.unlink()
                else:
                    with dest.open("a") as file:
                        file.write("# changed\n")
                git("add", "-A")
                git("commit", "-qm", "after")
                head = git("rev-parse", "HEAD")
                fake = repo / "cargo"
                fake.write_text(fake_cargo)
                fake.chmod(0o755)
                result = subprocess.run(["bash", str(ROOT / driver)], cwd=repo, text=True,
                    env={**env, "PATH": f"{repo}{os.pathsep}{env['PATH']}", "MODE": mode,
                         "BASE_SHA": base, "EXPECTED_HEAD": base if mode == "wrong_head" else head},
                    capture_output=True)
                skipped = path in ("README.md", sample + "README.md")
                calls = [json.loads(line) for line in (repo / "calls").read_text().splitlines()] if (repo / "calls").exists() else []
                self.assertEqual(result.returncode == 0, mode == "pass", result.stdout + result.stderr)
                if mode == "failed":
                    self.assertEqual(37, result.returncode)
                    self.assertIn("nested-phase diagnostics", result.stdout)
                if skipped or mode == "wrong_head":
                    self.assertEqual([], calls)
                elif mode == "lockchanged":
                    self.assertEqual([fetch_args], [args for args, _ in calls])
                else:
                    self.assertEqual([fetch_args, test_args], [args for args, _ in calls])
                    self.assertEqual("true", calls[1][1])

    def _native_dependency_preparation(self, platform: str) -> tuple[str, str, str]:
        import textwrap

        if platform == "Supported Proof":
            block = self._job_block(".github/workflows/em-ci-routed-rust.yml", "supported-proof")
        else:
            job = "ci-product-stable" if platform == "Linux" else "ci-product-windows"
            block = self._job_block(".github/workflows/product-proof.yml", job)
        name = f"Prepare locked native dependencies online for {platform} consumers"
        step = block[block.index(f"      - name: {name}\n"):]
        step = step.split("\n      - ", 1)[0]
        run_lines = []
        for line in step.split("        run: |\n", 1)[1].splitlines():
            if line and not line.startswith("          "):
                break
            run_lines.append(line)
        script = textwrap.dedent("\n".join(run_lines))
        if platform != "Windows":
            self.assertIn("shell: bash\n", step)
            self.assertTrue(script.startswith("set -euo pipefail\n"))
            program, suffix = script.split("python3 - <<'PY'\n", 1)[1].split("\nPY", 1)
            self.assertEqual("", suffix.strip())
        else:
            self.assertNotIn("shell: bash", step)
            program, suffix = script.split("@'\n", 1)[1].split("\n'@ | python -", 1)
            self.assertEqual("exit $LASTEXITCODE", suffix.strip())
        return block, step, program

    def test_native_dependency_preparation_is_finite_and_precedes_consumers(self) -> None:
        for platform, first_consumer in (
            ("Linux", "Qualify Linux static runner process and output contracts"),
            ("Windows", "Strict Clippy for native Windows runner contracts"),
            ("Supported Proof", "Qualify generated LR diagnostics with GLR enabled"),
        ):
            with self.subTest(platform=platform):
                block, step, _ = self._native_dependency_preparation(platform)
                self.assertIn("        timeout-minutes: 5\n", step)
                self.assertNotIn("continue-on-error", step)
                self.assertNotIn("        if:", step)
                self.assertLess(block.index("Swatinem/rust-cache@v2"), block.index(step))
                self.assertLess(block.index(step), block.index(first_consumer))

    def test_native_dependency_preparation_preserves_failures_and_lock_bytes(self) -> None:
        """Execute all three workflow programs with an actual fake Cargo subprocess.

        Only Cargo's executable is substituted; the embedded hash, failure and
        lock-refusal code runs unchanged. This is not native Cargo or PowerShell
        qualification.
        """
        import hashlib
        import json
        import tempfile
        import textwrap

        fake_cargo = textwrap.dedent('''\
            import json
            import os
            import pathlib
            import sys

            pathlib.Path("cargo-argv.json").write_text(json.dumps(sys.argv[1:]))
            change = os.environ["ADZE_PREP_TEST_CHANGE"]
            if change == "changed":
                with pathlib.Path("Cargo.lock").open("ab") as lock:
                    lock.write(b"# changed\\n")
            elif change == "removed":
                pathlib.Path("Cargo.lock").unlink()
            status = int(os.environ["ADZE_PREP_TEST_STATUS"])
            if status:
                print("fixture Cargo failure", file=sys.stderr)
            raise SystemExit(status)
        ''')
        lock_bytes = b"version = 4\r\n"
        lock_hash = hashlib.sha256(lock_bytes).hexdigest()
        cases = (
            ("unchanged", 0, 0), ("unchanged", 37, 37),
            ("changed", 0, 1), ("changed", 37, 37),
            ("removed", 0, 1), ("removed", 37, 37),
            ("missing-before", 0, 1),
        )
        for platform, target in (
            ("Linux", "host-tuple"),
            ("Windows", "x86_64-pc-windows-msvc"),
            ("Supported Proof", "host-tuple"),
        ):
            _, _, program = self._native_dependency_preparation(platform)
            # This adapter preserves the workflow's exact Cargo argument list
            # and check policy while using a portable executable fake child.
            harness = textwrap.dedent('''\
                import subprocess
                import sys

                real_run = subprocess.run
                def invoke(command, *, check):
                    assert command[0] == "cargo", command
                    assert check is False
                    return real_run([sys.executable, "fake-cargo.py", *command[1:]], check=check)
                subprocess.run = invoke
            ''') + "\nexec(" + repr(program) + ")\n"
            for change, cargo_status, expected_status in cases:
                with self.subTest(platform=platform, change=change, cargo_status=cargo_status):
                    with tempfile.TemporaryDirectory(prefix="adze-dependency-preparation-") as directory:
                        fixture = Path(directory)
                        (fixture / "fake-cargo.py").write_text(fake_cargo, encoding="utf-8")
                        if change != "missing-before":
                            (fixture / "Cargo.lock").write_bytes(lock_bytes)
                        result = subprocess.run(
                            [sys.executable, "-c", harness], cwd=fixture,
                            env={**os.environ, "ADZE_PREP_TEST_CHANGE": change,
                                 "ADZE_PREP_TEST_STATUS": str(cargo_status)},
                            capture_output=True, text=True, timeout=10,
                        )
                        self.assertEqual(expected_status, result.returncode, result.stdout + result.stderr)
                        argv = fixture / "cargo-argv.json"
                        if change == "missing-before":
                            self.assertFalse(argv.exists(), "unreadable lock must prevent preparation")
                            continue
                        self.assertEqual(
                            ["fetch", "--locked", "--target", target],
                            json.loads(argv.read_text(encoding="utf-8")),
                        )
                        self.assertIn(f"dependency_preparation_lock_before_sha256={lock_hash}", result.stdout)
                        self.assertIn(f"dependency_preparation_fetch_status={cargo_status}", result.stdout)
                        if cargo_status:
                            self.assertIn("fixture Cargo failure", result.stderr)
                        if change == "unchanged":
                            self.assertEqual(lock_bytes, (fixture / "Cargo.lock").read_bytes())
                            self.assertIn(f"dependency_preparation_lock_after_sha256={lock_hash}", result.stdout)
                        elif change == "changed":
                            changed_hash = hashlib.sha256(lock_bytes + b"# changed\n").hexdigest()
                            self.assertIn(f"dependency_preparation_lock_after_sha256={changed_hash}", result.stdout)
                            self.assertIn("changed Cargo.lock bytes", result.stderr)
                        else:
                            self.assertIn("could not read Cargo.lock afterward", result.stderr)

    def test_windows_job_is_selected_with_the_existing_non_pr_product_proof(self) -> None:
        import re

        path = ".github/workflows/product-proof.yml"
        linux = self._job_block(path, "ci-product-stable")
        windows = self._job_block(path, "ci-product-windows")
        self.assertEqual(
            re.search(r"^    if: (.+)$", linux, re.M).group(1),
            re.search(r"^    if: (.+)$", windows, re.M).group(1),
        )
        self.assertIn("needs: detect-stable-product-paths", windows)
        self.assertIn("runs-on: windows-2022", windows)
        self.assertNotIn("continue-on-error", windows)
        self.assertNotIn("shell: bash", windows)
        self.assertIn("toolchain: 1.95.0", windows)
        self.assertIn("components: clippy,rustfmt", windows)
        self.assertIn("targets: x86_64-pc-windows-msvc", windows)
        self.assertIn("EXPECTED_SHA: ${{ github.sha }}", windows)
        self.assertIn("$actualSha -cne $env:EXPECTED_SHA", windows)
        identity = windows.split("- name: Verify checkout and record native Windows identity", 1)[1].split("- name:", 1)[0]
        self.assertEqual(2, identity.count("if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }"))
        for token in ("ImageOS", "ImageVersion", "windows_build", "rustc -vV", "lock_sha256"):
            self.assertIn(token, windows)
        self.assertIn("run: python scripts/test_run_required_test.py\n", windows)
        self.assertNotIn("test_run_required_test.py SyntheticProcessControls", windows)

    def test_windows_guards_each_native_contract_and_strict_targeted_clippy(self) -> None:
        block = self._job_block(".github/workflows/product-proof.yml", "ci-product-windows")
        commands = [line.strip() for line in block.splitlines()
                    if line.strip().removeprefix("run: ").startswith("python scripts/run-required-test.py ")]
        self.assertEqual(22 + len(CLI_REFERENCE_CHECKS), len(commands))
        self.assertEqual(
            'python scripts/run-required-test.py --label "Windows preserved consumer upgrade" '
            "--expected-tests 1 -- cargo test --locked -p xtask --target x86_64-pc-windows-msvc "
            "--test consumer_upgrade -- --ignored --exact preserved_consumer_upgrade --format pretty --nocapture",
            commands[14],
        )
        self.assertEqual(
            'python scripts/run-required-test.py --label "Windows package-first qualification predicates" '
            "-- cargo test --locked -p xtask --target x86_64-pc-windows-msvc --bin xtask "
            "local_release_predicates::tests:: -- --format pretty --test-threads=1 "
            "| Tee-Object -Variable predicateOutput",
            commands[17],
        )
        self.assertIn(
            commands[17] + "\n          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }\n"
            "          $predicateOutput | python scripts/check_local_release_predicates.py\n"
            "          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }",
            block,
        )
        targets = [
            "--test runner_windows_process_contract -- --nocapture",
            "--test runner_windows_output_contract -- --nocapture",
            "--test runner_windows_protocol_contract -- --nocapture",
            "--test cli_test test_parse_static_tree_mode_emits_document_backed_tree -- --exact --nocapture",
            "--test cli_test test_parse_document_projection_modes_emit_schema_envelopes -- --exact --nocapture",
            "--test cli_test parse_document_json_modes_emit_recovery_diagnostics -- --exact --nocapture",
            "--bin adze generated_runner_argv_tests::test_generated_runner_protocol_args_precede_input_io -- --exact --nocapture",
            "--test runner_cache_process_contract -- --nocapture",
        ]
        self.assertEqual(len(commands[:8]), len(targets), "Windows guard target denominator changed")
        for command, target in zip(commands[:8], targets):
            self.assertIn("--label ", command)
            self.assertIn("-- cargo test --locked -p adze-cli --target x86_64-pc-windows-msvc ", command)
            self.assertTrue(command.endswith(target), command)
        self.assertEqual(
            'run: python scripts/run-required-test.py --label "Windows release command journal data" '
            "-- cargo test --locked -p xtask --target x86_64-pc-windows-msvc "
            "--test local_release_command_contract -- --nocapture",
            commands[8],
        )
        self.assertEqual(
            'python scripts/run-required-test.py --label "Windows starter journal and input retention" '
            "--required-suite windows-starter -- cargo test --locked -p xtask "
            "--target x86_64-pc-windows-msvc --bin xtask "
            "local_registry::starter::tests:: -- --format pretty --test-threads=1",
            commands[9],
        )
        self.assertIn(commands[9] + "\n          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }", block)
        self.assertEqual(
            'run: python scripts/run-required-test.py --label "Windows starter receipt export without clobber" '
            "-- cargo test --locked -p xtask --target x86_64-pc-windows-msvc --bin xtask "
            "local_release_receipt::tests::test_receipt_export_on_colliding_paths_preserves_retained_evidence "
            "-- --exact --nocapture",
            commands[10],
        )
        self.assertEqual(
            'run: python scripts/run-required-test.py --label "Windows Cargo lock and offline install assumptions" '
            "-- cargo test --locked -p xtask --target x86_64-pc-windows-msvc --bin xtask "
            "local_registry::provenance::tests::lock_fixture::test_actual_transformed_packaged_lock_prefetch_and_offline_install "
            "-- --exact --nocapture",
            commands[11],
        )
        self.assertEqual(
            'python scripts/run-required-test.py --label "Windows installed CLI image observations" '
            "-- cargo test --locked -p xtask --target x86_64-pc-windows-msvc "
            "--bin xtask -- installed_image staged_install --format pretty --test-threads=1 | Tee-Object -Variable imageOutput",
            commands[12],
        )
        self.assertIn(commands[12] + "\n          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }", block)
        image_names = (
            "local_registry::installed_image::tests::test_installed_image_receipt_keeps_one_exact_bin_basename",
            "local_registry::installed_image::tests::test_installed_image_bounds_and_hashes_raw_bytes",
            "local_registry::tests::test_installed_image_rejects_ambiguous_basename_before_cargo",
            "local_registry::tests::test_init_refuses_same_length_installed_image_replacement",
            "local_registry::tests::test_init_refuses_installed_image_byte_loss",
            *STAGED_INSTALL_CASES,
        )
        self.assertIn(
            "$expectedImagePasses = @(\n"
            + "".join(f"            'test {name} ... ok'\n" for name in image_names)
            + "          )",
            block,
        )
        self.assertIn("$imagePassed = @($imageOutput | Where-Object { $_ -cmatch '^test [a-z0-9_:]+ \\.\\.\\. ok$' })", block)
        self.assertIn('$missingImagePasses = @($expectedImagePasses | Where-Object { $imagePassed -cnotcontains $_ })', block)
        self.assertIn('if ($imagePassed.Count -ne $expectedImagePasses.Count -or $missingImagePasses.Count -ne 0) {', block)
        clippy = (
            "cargo clippy --locked -p adze-cli --target x86_64-pc-windows-msvc --bin adze "
            "--test runner_windows_process_contract --test runner_windows_output_contract "
            "--test runner_windows_protocol_contract --test runner_cache_process_contract -- -D warnings"
        )
        self.assertIn(clippy, block)

    def test_cli_reference_checks_run_once_on_each_native_host(self) -> None:
        for platform, job, python, target in [
            ("Linux", "ci-product-stable", "python3", ""),
            ("Windows", "ci-product-windows", "python", " --target x86_64-pc-windows-msvc"),
        ]:
            block = self._job_block(".github/workflows/product-proof.yml", job)
            steps = [step.strip() for step in block.split("\n      - ")[1:]]
            for label, selector in CLI_REFERENCE_CHECKS:
                with self.subTest(platform=platform, selector=selector):
                    # Each step should propagate failure, without a condition
                    # or a second command hiding a nonzero exit in PowerShell.
                    expected = (
                        f"name: Qualify {platform} {label}\n"
                        f'        run: {python} scripts/run-required-test.py --label "{platform} {label}" '
                        f"-- cargo test --locked -p adze-cli{target} {selector} -- --exact"
                    )
                    self.assertEqual([expected], [step for step in steps if selector in step])

    def test_cli_requires_complete_native_suites(self) -> None:
        for platform, job, python, target in [
            ("Linux", "ci-product-stable", "python3", ""),
            ("Windows", "ci-product-windows", "python", " --target x86_64-pc-windows-msvc"),
        ]:
            block = self._job_block(".github/workflows/product-proof.yml", job)
            for suite, required in [
                ("doctor_cli", platform.lower() + "-doctor-cli"),
                ("doctor_report", "doctor-report"),
                ("build_watch", "build-watch"),
                ("grammar_diagnostics", "grammar-diagnostics"),
                ("leaf_diagnostics", "leaf-diagnostics"),
                ("grammar_docs", platform.lower() + "-grammar-docs"),
            ]:
                invocation = (
                    f'{python} scripts/run-required-test.py --label "{platform} {suite}" '
                    f'--required-suite {required} -- cargo test --locked -p adze-cli{target} '
                    f'--test {suite} -- --format pretty --test-threads=1'
                )
                self.assertEqual(1, block.count(invocation), invocation)

    def test_native_grammar_guards_select_shared_and_unix_cases(self) -> None:
        required = runpy.run_path(str(ROOT / "scripts/run-required-test.py"))["required_names"]
        inventory = json.loads((ROOT / "scripts/required-test-suites.json").read_bytes())
        shared = set(inventory["grammar-docs"])
        unix = set(inventory["unix-grammar-docs-extra"])
        self.assertIn("test_doc_preserves_symlinked_sources", unix)
        self.assertEqual(shared, required("windows-grammar-docs"))
        self.assertEqual(shared | unix, required("linux-grammar-docs"))
        for suite in ("build-watch", "grammar-diagnostics", "leaf-diagnostics"):
            self.assertEqual(set(inventory[suite]), required(suite))

    def test_windows_guard_requires_all_registry_server_outcomes_and_keeps_the_log(self) -> None:
        block = self._job_block(".github/workflows/product-proof.yml", "ci-product-windows")
        command = (
            'python scripts/run-required-test.py --label "Windows registry child cleanup" '
            '-- cargo test --locked -p xtask --target x86_64-pc-windows-msvc --bin xtask '
            '-- local_registry::tests::test_http_server_ --format pretty --test-threads=1 '
            '| Tee-Object -FilePath "$env:RUNNER_TEMP/registry-child.log"'
        )
        self.assertEqual(1, block.count(command + "\n          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }"))
        expected = (
            "test_http_server_eof_classification_uses_reaped_status",
            "test_http_server_nonzero_exit_retains_real_status_and_stderr",
            "test_http_server_malformed_and_zero_ports_fail_closed",
            "test_http_server_oversized_unterminated_port_line_is_bounded",
            "test_http_server_premature_eof_is_distinct_from_timeout_and_nonzero",
            "test_http_server_no_handshake_timeout_is_bounded",
            "test_http_server_drains_and_caps_stderr_before_protocol_failure",
            "test_http_server_only_missing_executable_uses_fallback",
            "test_http_server_started_failure_never_tries_fallback",
            "test_http_server_success_and_early_guard_drop_reap_owned_child",
            "test_http_server_config_write_failure_allows_successful_retry",
            "test_http_server_space_unicode_path_serves_selected_root_on_windows",
        )
        self.assertIn(
            "$expectedServerPasses = @(\n"
            + "".join(f"            'test local_registry::tests::{name} ... ok'\n" for name in expected)
            + "          )",
            block,
        )
        self.assertIn('$serverOutput = Get-Content -LiteralPath "$env:RUNNER_TEMP/registry-child.log"', block)
        self.assertIn("$serverPassed = @($serverOutput | Where-Object { $_ -cmatch '^test [a-z0-9_:]+ \\.\\.\\. ok$' })", block)
        self.assertIn('$missingServerPasses = @($expectedServerPasses | Where-Object { $serverPassed -cnotcontains $_ })', block)
        self.assertIn('if ($serverPassed.Count -ne $expectedServerPasses.Count -or $missingServerPasses.Count -ne 0) {', block)
        self.assertIn("id: windows_registry_child", block)
        self.assertIn("if: always() && steps.windows_registry_child.outcome != 'skipped'", block)
        self.assertIn("name: registry-child-windows-${{ github.run_id }}-${{ github.run_attempt }}", block)
        self.assertIn("path: ${{ runner.temp }}/registry-child.log\n          if-no-files-found: error", block)

    def test_linux_selects_native_cache_and_direct_runner_controls(self) -> None:
        block = self._job_block(".github/workflows/product-proof.yml", "ci-product-stable")
        self.assertIn(
            "run_contract 'disabled cache native process and candidate controls' cargo test --locked -p adze-cli --test runner_cache_process_contract -- --nocapture",
            block,
        )
        self.assertIn(
            "run_contract 'direct runner protocol admission' cargo test --locked -p adze-cli --bin adze tests::test_direct_runner_keeps_completed_output_admission -- --exact --nocapture",
            block,
        )
        self.assertIn(
            "cargo clippy --locked -p adze-cli --bin adze "
            "--test runner_process_contract --test runner_output_contract "
            "--test runner_protocol_contract --test runner_cache_process_contract "
            "--test runner_linux_signal_contract --test runner_warden_contract -- -D warnings",
            block,
        )

    def test_required_product_aggregate_receives_the_windows_result(self) -> None:
        block = self._job_block(".github/workflows/product-proof.yml", "product-proof-result")
        self.assertIn(
            "needs: [detect-stable-product-paths, pr-canary-plan, ci-product-stable, ci-product-windows]",
            block,
        )
        self.assertIn("RUN_UPGRADE: ${{ needs.detect-stable-product-paths.outputs.run_upgrade }}", block)
        self.assertIn("WINDOWS_RESULT: ${{ needs.ci-product-windows.result }}", block)
        self.assertIn("name: Product Proof Result", block)
        self.assertIn("always() &&", block)

    def test_ready_for_review_triggers_both_workflows(self) -> None:
        import re

        for path in (
            ".github/workflows/product-proof.yml",
            ".github/workflows/em-ci-routed-rust.yml",
        ):
            with self.subTest(workflow=path):
                text = (ROOT / path).read_text(encoding="utf-8")
                match = re.search(r"pull_request:\s*\n\s*types:\s*\[([^\]]*)\]", text)
                self.assertIsNotNone(match, f"pull_request types not found in {path}")
                assert match is not None
                self.assertIn("ready_for_review", match.group(1))

    def test_result_jobs_always_run_and_delegate_to_evaluator(self) -> None:
        cases = [
            (".github/workflows/product-proof.yml", "product-proof-result", "product"),
            (".github/workflows/em-ci-routed-rust.yml", "rust-small-result", "rust"),
        ]
        for path, job, kind in cases:
            with self.subTest(job=job):
                block = self._job_block(path, job)
                self.assertIn("always() &&", block)
                self.assertNotIn("!= 'cancelled'", block)
                self.assertNotIn('!= "cancelled"', block)
                self.assertNotIn("result != 'cancelled'", block)
                self.assertIn(f"evaluate-required-result.py {kind}", block)
                self.assertIn("actions/checkout", block)


if __name__ == "__main__":
    unittest.main(verbosity=2)
