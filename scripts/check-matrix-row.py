#!/usr/bin/env python3
"""Check one unfiltered Cargo matrix row against its own libtest inventory."""

import argparse
import os
import re
import shlex
import subprocess
import sys


# Each Cargo command can invoke many harnesses, including empty ones. Compare
# names within each harness because two executables can use the same test name.
LIST_END = re.compile(r"(\d+) tests?, 0 benchmarks?")
START = re.compile(r"running (\d+) tests?")
PROGRESS = re.compile(r"test (.+) has been running for over 60 seconds")
RESULT = re.compile(
    r"test (.+?)(?: - (?:should panic|compile fail))? \.\.\. (ok|ignored(?:, .*)?)"
)
SUMMARY = re.compile(
    r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; "
    r"0 measured; 0 filtered out; finished in [0-9]+(?:\.[0-9]+)?s"
)


def cargo(args: list[str], *, listing: bool) -> list[str]:
    command = ["cargo", "test", *args]
    if listing:
        command += ["--", "--list"]
    print("+", shlex.join(command), flush=True)
    # Leave diagnostics on stderr. Compiler warnings can contain qualified
    # names, and a failed or cancelled child takes priority over its output.
    output = bytearray()
    with subprocess.Popen(
        command, stdout=subprocess.PIPE, env={**os.environ, "CARGO_TERM_COLOR": "never"}
    ) as process:
        while chunk := process.stdout.read1(65536):
            output.extend(chunk)
            if not listing:
                sys.stdout.buffer.write(chunk)
                sys.stdout.buffer.flush()
        status = process.wait()
    if status:
        if listing:
            sys.stdout.buffer.write(output)
        code = status if status > 0 else 128 - status
        print(f"Cargo exited with status {code}", file=sys.stderr)
        raise SystemExit(code)
    if not output.endswith(b"\n"):
        raise ValueError("empty or truncated libtest output")
    return output.decode("utf-8").splitlines()


def inventory(lines: list[str]) -> list[set[str]]:
    suites = []
    names = set()
    for line in lines:
        if not line:
            continue
        if line.endswith(": test"):
            name = line.removesuffix(": test")
            if not name or name in names:
                raise ValueError(f"empty or duplicate test name {name!r}")
            names.add(name)
        elif (end := LIST_END.fullmatch(line)) and int(end[1]) == len(names):
            suites.append(names)
            names = set()
        else:
            raise ValueError(f"unexpected libtest inventory line {line!r}")
    if names:
        raise ValueError("incomplete libtest inventory")
    if not any(suites):
        raise ValueError("no tests discovered")
    return suites


def verify(lines: list[str], suites: list[set[str]], required: str | None) -> int:
    """Count named passes only after each harness agrees with its summary."""
    completed = passed = 0
    ok = ignored = 0
    required_passed = False
    pending = None
    for line in lines:
        if start := START.fullmatch(line):
            if pending is not None or completed >= len(suites):
                raise ValueError("missing summary or extra harness")
            pending = suites[completed].copy()
            if int(start[1]) != len(pending):
                raise ValueError(f"running {start[1]} tests but discovered {len(pending)}")
            ok = ignored = 0
        elif progress := PROGRESS.fullmatch(line):
            if pending is None or progress[1] not in pending:
                raise ValueError(f"unexpected test progress {line!r}")
        elif result := RESULT.fullmatch(line):
            name = result[1]
            if pending is None or name not in pending:
                raise ValueError(f"unexpected or repeated test result {name!r}")
            pending.remove(name)
            if result[2] == "ok":
                ok += 1
                required_passed |= name == required
            else:
                ignored += 1
        elif summary := SUMMARY.fullmatch(line):
            if pending is None or pending or (int(summary[1]), int(summary[2])) != (ok, ignored):
                raise ValueError("summary differs from listed and observed test names")
            passed += ok
            completed += 1
            pending = None
        elif line.lstrip().startswith(("running ", "test ")) or "test result:" in line:
            raise ValueError(f"unexpected libtest output {line!r}")
    if completed != len(suites):
        raise ValueError(f"completed {completed} of {len(suites)} harnesses")
    if not passed:
        raise ValueError("no passing tests executed")
    if required and not required_passed:
        raise ValueError(f"required test did not pass: {required}")
    return passed


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--require", help="a named test that must execute and pass")
    parser.add_argument("label")
    parser.add_argument("args", nargs=argparse.REMAINDER)
    row = parser.parse_args()
    print(f"[matrix] {row.label}", flush=True)
    try:
        suites = inventory(cargo(row.args, listing=True))
        passed = verify(cargo(row.args, listing=False), suites, row.require)
    except (OSError, ValueError) as error:
        sys.exit(f"[matrix] {row.label}: {error}")
    selected = sum(map(len, suites))
    print(f"[matrix] {row.label}: selected {selected}, passed {passed}, ignored {selected - passed}")


if __name__ == "__main__":
    main()
