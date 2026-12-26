#!/usr/bin/env python3
"""Run one native test command and require executed passing libtest evidence.

The child receives an argv list without a shell. Its merged stdout/stderr is
streamed byte-for-byte, including on failure. A successful process must provide
complete libtest summaries, no failed tests, and at least one passed test.
Ignored, measured, filtered-out and zero-selection rows do not count as passes.
An optional --expected-tests count requires one complete, unfiltered suite with
exactly that many passes and no ignored or measured tests. This checks the
reported denominator. Use --required-suite with captured pretty output to
require each listed name once and admit additional passes. This inspects
libtest output only and makes no claim about compiled source provenance.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

SUMMARY = re.compile(
    r"test result: (?P<result>ok|FAILED)\. "
    r"(?P<passed>[0-9]+) passed; (?P<failed>[0-9]+) failed; "
    r"(?P<ignored>[0-9]+) ignored; (?P<measured>[0-9]+) measured; "
    r"(?P<filtered>[0-9]+) filtered out; "
    r"finished in [0-9]+(?:\.[0-9]+)?s"
)


# CLI and generated parser targets run in full. Only the starter selection is a namespace
# within a larger xtask binary, so it can report unrelated filtered tests.
SUITES = {
    "generated-lr": ("generated-engines", "generated-lr-only"),
    "generated-glr": ("generated-engines", "generated-glr-only"),
    "streaming-depth": ("streaming-depth",),
    "streaming-failures": ("streaming-failures",),
    "document-projections": ("document-projections",),
    "generated-compat": ("generated-compat",),
    "field-consumers": ("field-consumers",),
    "document-storage": ("document-storage",),
    "linux-doctor-cli": ("doctor-cli",),
    "windows-doctor-cli": ("doctor-cli", "windows-doctor-extra"),
    "doctor-report": ("doctor-report",),
    "windows-starter": ("windows-starter",),
    "build-watch": ("build-watch",),
    "grammar-diagnostics": ("grammar-diagnostics",),
    "leaf-diagnostics": ("leaf-diagnostics",),
    "windows-grammar-docs": ("grammar-docs",),
    "linux-grammar-docs": ("grammar-docs", "unix-grammar-docs-extra"),
}
STARTER = "local_registry::starter::tests::"


def unique_groups(pairs: list[tuple[str, object]]) -> dict:
    groups = {}
    for key, value in pairs:
        if key in groups:
            raise ValueError(f"duplicate test group: {key}")
        groups[key] = value
    return groups


def valid_test_name(name: str) -> bool:
    return all(part.removeprefix("r#").isidentifier() for part in name.split("::"))


def required_names(suite: str) -> set[str]:
    path = Path(__file__).with_name("required-test-suites.json")
    inventory = json.loads(path.read_bytes(), object_pairs_hook=unique_groups)
    names: set[str] = set()
    for group in SUITES[suite]:
        entries = inventory[group]
        if not isinstance(entries, list) or not entries:
            raise ValueError(f"missing or empty group {group}")
        for name in entries:
            if not isinstance(name, str) or not valid_test_name(name) or name in names:
                raise ValueError(f"invalid or duplicate test name in {group}: {name!r}")
            if suite == "windows-starter" and not name.startswith(STARTER):
                raise ValueError(f"expected a starter test, got {name!r}")
            names.add(name)
    return names


def message(text: str) -> None:
    sys.stdout.buffer.write((text + "\n").encode("utf-8"))
    sys.stdout.buffer.flush()


class TestEvidence:
    """Inspect complete output lines while the original bytes are forwarded."""

    def __init__(self, expected_tests: int | None = None, suite: str | None = None) -> None:
        self.expected_tests = expected_tests
        self.suite = suite
        self.required = required_names(suite) if suite else set()
        self.observed: set[str] = set()
        self.running: str | None = None
        self.pending = b""
        self.summaries = 0
        self.passed = 0
        self.error: str | None = None

    def reject(self, reason: str) -> None:
        if self.error is None:
            self.error = reason

    def record_pass(self, name: str, terminated: bool) -> None:
        if not valid_test_name(name) or not terminated or self.running is None or self.summaries:
            self.reject(f"unexpected named test result: {name}")
        if self.suite == "windows-starter" and not name.startswith(STARTER):
            self.reject(f"test outside the starter selection: {name}")
        if name in self.observed:
            self.reject(f"duplicate test result: {name}")
        self.observed.add(name)

    def line(self, raw: bytes, *, terminated: bool) -> None:
        text = raw.removesuffix(b"\r").decode("utf-8", errors="replace")
        if self.suite:
            # Match complete passes first. Rust paths like result::case
            # begin with the same bytes as a libtest summary.
            # A should_panic annotation does not change the compiled name.
            if match := re.fullmatch(r"test (\S+)(?: - should panic)? \.\.\. ok", text):
                self.record_pass(match[1], terminated)
                return
            if match := re.fullmatch(r"running ([0-9]+) tests?", text):
                if self.running is not None or self.summaries:
                    self.reject("named suite requires one test harness")
                self.running = match[1]
            elif text.startswith("test ") and not text.startswith("test result:"):
                self.reject(f"unexpected named test result: {text}")
        if re.search(r"\bFAILED\b", text):
            self.reject("output contains a FAILED result")
        if not text.startswith("test result") and "test result:" not in text:
            return
        match = SUMMARY.fullmatch(text)
        if match is None or not terminated:
            self.reject("missing, truncated or malformed libtest summary")
            return
        try:
            passed, failed = int(match["passed"]), int(match["failed"])
            excluded = (
                tuple(int(match[field]) for field in ("ignored", "measured", "filtered"))
                if self.expected_tests is not None or self.suite else ()
            )
        except ValueError:
            self.reject("malformed libtest summary count")
            return
        self.summaries += 1
        if match["result"] != "ok" or failed != 0:
            self.reject("libtest reported failed tests")
        self.passed += passed
        if self.suite:
            ignored, measured, filtered = excluded
            if ignored or measured or (filtered and self.suite != "windows-starter"):
                self.reject(f"unexpected exclusions in {self.suite}: {ignored} ignored, "
                            f"{measured} measured, {filtered} filtered")
        if self.expected_tests is not None:
            if passed != self.expected_tests:
                self.reject(f"expected exactly {self.expected_tests} passed tests, observed {passed}")
            if any(excluded):
                self.reject("exact suite must have zero ignored, measured and filtered-out tests")

    def feed(self, data: bytes) -> None:
        self.pending += data
        while b"\n" in self.pending:
            line, self.pending = self.pending.split(b"\n", 1)
            self.line(line, terminated=True)

    def finish(self) -> str | None:
        if self.pending:
            self.line(self.pending, terminated=False)
        if self.error is not None:
            return self.error
        if self.suite:
            if self.summaries != 1:
                return f"named suite requires one complete summary, observed {self.summaries}"
            missing = self.required - self.observed
            if missing:
                message = "missing: " + ", ".join(sorted(missing))
                if additional := self.observed - self.required:
                    message += "; additional: " + ", ".join(sorted(additional))
                return message
            if self.running != str(self.passed) or len(self.observed) != self.passed:
                return (f"named suite announced {self.running} tests, observed {len(self.observed)} "
                        f"unique passes, summary reported {self.passed}")
        if self.expected_tests is not None and self.summaries != 1:
            return f"exact suite requires one complete summary, observed {self.summaries}"
        if self.summaries == 0:
            return "no complete libtest summary was produced"
        if self.passed == 0:
            return "no passing tests executed (zero selection or ignored-only output)"
        return None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--label", required=True)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--required-suite", choices=sorted(SUITES),
                           help="require named passes with --format pretty and captured output")
    selection.add_argument(
        "--expected-tests", type=int, metavar="N",
        help="require one summary with exactly N passes and zero ignored/measured/filtered tests",
    )
    parser.add_argument("command", nargs=argparse.REMAINDER, help="-- executable [arguments...]")
    arguments = parser.parse_args(argv)
    if arguments.expected_tests is not None and arguments.expected_tests <= 0:
        parser.error("--expected-tests must be a positive integer")
    command = arguments.command
    if command[:1] == ["--"]:
        command = command[1:]
    if not command:
        parser.error("a native test command is required after --")

    message(f"[required test] {arguments.label}")
    message("argv=" + json.dumps(command, ensure_ascii=False))
    environment = {**os.environ, "CARGO_TERM_COLOR": "never"}
    try:
        evidence = TestEvidence(arguments.expected_tests, arguments.required_suite)
    except (KeyError, OSError, TypeError, ValueError) as error:
        parser.error(f"invalid required suite inventory: {error}")
    try:
        with subprocess.Popen(
            command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=environment
        ) as process:
            assert process.stdout is not None
            while chunk := process.stdout.read1(65536):
                sys.stdout.buffer.write(chunk)
                sys.stdout.buffer.flush()
                evidence.feed(chunk)
            status = process.wait()
    except OSError as error:
        message(f"[required test] {arguments.label}: could not run child: {error}")
        return 2

    problem = evidence.finish()
    if status != 0:
        message(f"[required test] {arguments.label}: child exited with status {status}")
        return status
    if problem is not None:
        message(f"[required test] {arguments.label}: {problem}")
        return 1
    message(
        f"[required test] {arguments.label}: {evidence.passed} passed tests "
        f"in {evidence.summaries} complete summaries"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
