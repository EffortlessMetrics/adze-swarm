#!/usr/bin/env python3
"""Count the instructions that Adze runs to parse five files.

Callgrind counts them, so the speed of the machine does not matter. The five
grammars are imported, so all files run on adze-engine. CSS, JSON and Lua have no
conflicts, Java and Python have some. Every count is compared with
benchmarks/instructions/expected.json. Needs Linux and valgrind.

    python3 scripts/count-parse-instructions.py            compare
    python3 scripts/count-parse-instructions.py --update   accept the counts

Exit status: 0 within the limit, 1 slower, 2 when nothing could be compared.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATE = ROOT / "benchmarks" / "instructions"
EXPECTED = CRATE / "expected.json"
CASES = {
    "css": ("plain", "page.css"),
    "java": ("conflicts", "Ledger.java"),
    "json": ("plain", "inventory.json"),
    "lua": ("plain", "queue.lua"),
    "python": ("conflicts", "report.py"),
}
# glibc picks its memcpy and strlen by processor, which changes a count by up to
# 2.4 percent. Take the same plain versions on every machine.
GLIBC_TUNABLES = "glibc.cpu.hwcaps=-AVX2,-AVX,-ERMS,-FSRM,-SSE4_2"


def build(target):
    """Build the program that parses one file and return its path."""
    # Use the dependency versions of the repository.
    shutil.copyfile(ROOT / "Cargo.lock", CRATE / "Cargo.lock")
    metadata = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version", "1"],
            cwd=CRATE,
            check=True,
            stdout=subprocess.PIPE,
        ).stdout
    )
    environment = dict(os.environ)
    for package in metadata["packages"]:
        language = package["name"].removeprefix("tree-sitter-")
        if language in CASES and language != package["name"]:
            grammar = Path(package["manifest_path"]).parent / "src" / "grammar.json"
            environment[f"ADZE_GRAMMAR_{language.upper()}"] = str(grammar)
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--target-dir", str(target)],
        cwd=CRATE,
        env=environment,
        check=True,
    )
    return target / "release" / "adze-instruction-counts"


def count(program, language, target):
    """Return the instructions of one parse."""
    run = subprocess.run(
        [
            "valgrind",
            "--tool=callgrind",
            f"--callgrind-out-file={target}/callgrind.{language}",
            "--toggle-collect=adze_counted_parse",
            str(program),
            language,
            str(CRATE / "sources" / CASES[language][1]),
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        env={**os.environ, "GLIBC_TUNABLES": GLIBC_TUNABLES},
        text=True,
    )
    collected = re.search(r"Collected : (\d+)", run.stdout)
    if run.returncode or not collected or int(collected[1]) == 0:
        raise RuntimeError(f"cannot count {language}:\n{run.stdout}")
    return int(collected[1])


def compare(expected, counts, limit):
    """Return the rows of the report, and the cases above and below the limit."""
    rows, slower, faster = [], [], []
    for case in sorted(expected.keys() | counts.keys()):
        old, new = expected.get(case), counts.get(case)
        if old is None or new is None:
            # A case that is not compared must not look like a pass.
            slower.append(case)
            rows.append((case, old, new, None, "no expected count" if old is None else "not run"))
            continue
        change = (new - old) * 100 / old
        result = "ok"
        if change > limit:
            slower.append(case)
            result = "slower"
        elif change < -limit:
            faster.append(case)
            result = "faster"
        rows.append((case, old, new, change, result))
    return rows, slower, faster


def report(rows, slower, faster, limit):
    def number(value):
        return "" if value is None else f"{value:,}"

    lines = [
        "## Instructions per parse",
        "",
        f"Limit: {limit} percent above the expected count.",
        "",
        "| Case | Expected | Counted | Change | |",
        "| --- | ---: | ---: | ---: | --- |",
    ]
    for case, old, new, change, result in rows:
        percent = "" if change is None else f"{change:+.2f}%"
        lines.append(f"| {case} | {number(old)} | {number(new)} | {percent} | {result} |")
    lines.append("")
    if slower:
        lines.append(f"More instructions than recorded, or not compared: {', '.join(slower)}.")
    if faster:
        lines.append(f"Fewer instructions than recorded: {', '.join(faster)}.")
    if slower or faster:
        lines.append(
            "If this is meant, put the `expected.json` from the run's artifact into "
            "`benchmarks/instructions/`, or run "
            "`python3 scripts/count-parse-instructions.py --update`, and commit it."
        )
    else:
        lines.append("Every count is within the limit.")
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--update", action="store_true", help="write the counts to expected.json")
    parser.add_argument("--output", type=Path, help="also write report.md and expected.json here")
    arguments = parser.parse_args()
    if not shutil.which("valgrind"):
        print("valgrind is not installed", file=sys.stderr)
        return 2

    target = ROOT / "target" / "instruction-counts"
    target.mkdir(parents=True, exist_ok=True)
    try:
        program = build(target)
        with ThreadPoolExecutor(os.cpu_count()) as pool:
            counted = pool.map(lambda language: count(program, language, target), CASES)
            counts = {f"{CASES[language][0]}/{language}": n for language, n in zip(CASES, counted)}
        counts = dict(sorted(counts.items()))
    except (RuntimeError, subprocess.CalledProcessError) as error:
        print(error, file=sys.stderr)
        return 2

    recorded = json.loads(EXPECTED.read_text())
    limit = recorded["limit_percent"]
    rows, slower, faster = compare(recorded["instructions"], counts, limit)
    text = report(rows, slower, faster, limit)
    print(text)
    updated = json.dumps({"limit_percent": limit, "instructions": counts}, indent=2) + "\n"
    if arguments.output:
        arguments.output.mkdir(parents=True, exist_ok=True)
        (arguments.output / "report.md").write_text(text)
        (arguments.output / "expected.json").write_text(updated)
    if arguments.update:
        EXPECTED.write_text(updated)
        print(f"Wrote {EXPECTED.relative_to(ROOT)}")
        return 0
    return 1 if slower else 0


if __name__ == "__main__":
    sys.exit(main())
