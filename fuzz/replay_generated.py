"""Replay the five #1071 runtime suites on Linux, with a new log directory per run."""

import argparse
import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TESTS = ROOT / "runtime/tests"
FEATURES = ["pure-rust", "glr", "runtime-e2e", "ts-compat"]
SUITES = {
    "corpus_replay_1071": 6,
    "streaming_replay_invariants": 9,
    "reliability_campaign": 6,
    "reliability_streaming_glr": 7,
    "reliability_bounded_nesting": 6,
}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def corpus():
    paths = sorted((TESTS / "corpus_1071").iterdir())
    if len(paths) != 12 or any(not p.is_file() or p.stat().st_size > 4096 for p in paths):
        raise ValueError("expected 12 original files, each at most 4096 bytes")
    # Hash the ordered names and individual SHA-256 values, including empty input.
    records = "".join(f"{digest(p)}  {p.name}\n" for p in paths)
    return hashlib.sha256(records.encode()).hexdigest()


def artifacts(build):
    binaries = {}
    finished = False
    for line in build:
        if finished:
            raise ValueError("unexpected Cargo output after build-finished")
        item = json.loads(line)
        if item.get("reason") == "build-finished":
            finished = item["success"] is True
            if not finished:
                raise ValueError("Cargo build failed")
        if item.get("reason") != "compiler-artifact" or not item["executable"]:
            continue
        target = item["target"]
        if "test" not in target["kind"]:
            continue
        name = target["name"]
        if (Path(item["manifest_path"]) != TESTS.parent / "Cargo.toml"
                or Path(target["src_path"]) != TESTS / f"{name}.rs"):
            raise ValueError(f"wrong checkout for {name}")
        if name in binaries or set(item["features"]) != {"default", *FEATURES}:
            raise ValueError(f"duplicate or wrong feature profile for {name}")
        executable = Path(item["executable"])
        if executable in binaries.values():
            raise ValueError(f"duplicate executable path for {name}")
        binaries[name] = executable
    if not finished:
        raise ValueError("missing final Cargo build result")
    if binaries.keys() != SUITES.keys():
        raise ValueError(f"expected {sorted(SUITES)}, built {sorted(binaries)}")
    return binaries


def run(log, command, *, stdout=None):
    print("argv", json.dumps([str(arg) for arg in command]), file=log)
    try:
        result = subprocess.run(command, cwd=ROOT, stdout=stdout or log, stderr=log)
    except KeyboardInterrupt:
        print("cancelled", file=log)
        raise
    except OSError as error:
        print(f"could not start command: {error}", file=log)
        raise
    print("exit", result.returncode, file=log)
    result.check_returncode()


def run_suite(log, name, exe, seconds, images):
    # Time the existing test guard and child together. The address space
    # limit belongs to the native test process, never to the compiler.
    count = SUITES[name]
    print(f"target={name} expected={count} executable={exe}", file=log)
    fingerprint = digest(exe)
    print(f"sha256={fingerprint}", file=log)
    # Several targets have exactly six tests. Counts alone cannot
    # distinguish a second run of a copied or aliased test binary.
    if fingerprint in images:
        raise ValueError(f"{name} has the same executable as {images[fingerprint]}")
    images[fingerprint] = name
    run(log, ["timeout", "-k", "2s", f"{seconds}s", sys.executable,
              "scripts/run-required-test.py", "--label", name, "--expected-tests", str(count),
              "--", "prlimit", "--as=1073741824", "--core=0", "--", exe,
              "--test-threads=1", "--nocapture"])


def replay(output, offline):
    output.mkdir(parents=True, exist_ok=False)
    with (output / "replay.log").open("w", encoding="utf-8", buffering=1) as log:
        run(log, ["git", "rev-parse", "HEAD", "HEAD^{tree}"])
        run(log, ["git", "status", "--short"])
        run(log, ["rustc", "-vV"])
        run(log, ["cargo", "-V"])
        print(f"PROPTEST_RNG_SEED={os.environ['PROPTEST_RNG_SEED']}", file=log)
        initial = corpus()
        print(f"corpus_sha256={initial} lock_sha256={digest(ROOT / 'Cargo.lock')}", file=log)
        command = ["cargo", "test", "--locked", "-p", "adze", "--features", ",".join(FEATURES)]
        if offline:
            command.append("--offline")
        for target in SUITES:
            command.extend(["--test", target])
        with (output / "build.jsonl").open("w+b") as build:
            run(log, ["timeout", "-k", "10s", "1200s", *command, "--no-run",
                      "--message-format=json-render-diagnostics"], stdout=build)
            build.seek(0)
            binaries = artifacts(build)

        images = {}
        deadline = time.monotonic() + 120
        for name in SUITES:
            seconds = min(20, int(deadline - time.monotonic()))
            if seconds <= 0:
                raise TimeoutError("runtime replay budget exhausted")
            run_suite(log, name, binaries[name], seconds, images)
        if time.monotonic() > deadline or corpus() != initial:
            raise RuntimeError("replay exceeded its budget or the corpus changed")
        print(f"complete suites={len(SUITES)} passed={sum(SUITES.values())}", file=log)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for build.jsonl and replay.log")
    parser.add_argument("--offline", action="store_true", help="use a warm Cargo cache")
    args = parser.parse_args()
    os.environ["PROPTEST_RNG_SEED"] = "1071"
    try:
        replay(args.output.resolve(), args.offline)
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Replay did not complete. {error}\n")
    print(f"Replay passed. See {args.output / 'replay.log'}")
