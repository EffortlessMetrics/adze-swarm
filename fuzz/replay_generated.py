"""Replay five #1071 suites or run a bounded generated-input campaign on Linux."""

import argparse
import hashlib
import json
import os
import random
import re
import runpy
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TESTS = ROOT / "runtime/tests"
FEATURES = ["pure-rust", "glr", "runtime-e2e", "ts-compat"]
# Cargo reports the resolved set. ts-compat enables the serde_json dependency.
RESOLVED_FEATURES = {"default", "serde_json", *FEATURES}
SUITES = {
    "corpus_replay_1071": 8,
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


def artifacts(build, suites=SUITES):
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
        if name in binaries or set(item["features"]) != RESOLVED_FEATURES:
            raise ValueError(f"duplicate or wrong feature profile for {name}")
        executable = Path(item["executable"])
        if executable in binaries.values():
            raise ValueError(f"duplicate executable path for {name}")
        binaries[name] = executable
    if not finished:
        raise ValueError("missing final Cargo build result")
    if binaries.keys() != suites.keys():
        raise ValueError(f"expected {sorted(suites)}, built {sorted(binaries)}")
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


MAX_BYTES = 16
MUTATION_TEST = "generated_mutations_1071"


def mutations(count, seed):
    """Vary valid expressions, invalid suffixes, raw bytes and original files."""
    rng = random.Random(seed)
    originals = [p.read_bytes() for p in sorted((TESTS / "corpus_1071").iterdir())]
    fragments = [b"0", b"9", b"+", b"-", b"*", b"/", b" ", b"\n", b"\0",
                 b"\xff", "λ".encode(), "😀".encode(), b"2147483648"]
    for index in range(count):
        if index % 8 < 3:
            value = str(rng.randrange(100)).encode()
            for _ in range(rng.randrange(5)):
                value += rng.choice([b"-", b"*"]) + str(rng.randrange(100)).encode()
            yield value + [b"", b"\0", b"\xff"][index % 8]
        elif index % 8 == 3:
            yield rng.randbytes(rng.randrange(1, MAX_BYTES + 1))
        else:
            value = rng.choice(originals)
            for _ in range(rng.randint(1, 4)):
                pos = rng.randrange(len(value) + 1)
                removed = rng.randrange(3)
                inserted = rng.choice([b"", rng.choice(fragments), rng.randbytes(1)])
                value = (value[:pos] + inserted + value[pos + removed:])[:MAX_BYTES]
            yield value


def outcome(raw, value):
    """Require one report for these exact bytes and only the eligible routes."""
    if not raw.endswith("\n"):
        raise ValueError("unterminated mutation output")
    rows = [line.removesuffix("\r") for line in raw.split("\n") if line.startswith("mutation ")]
    prefix = f"mutation hex={value.hex()} "
    if len(rows) != 1 or not rows[0].startswith(prefix):
        raise ValueError("missing, duplicate or mismatched mutation report")
    facts = rows[0][len(prefix):]
    try:
        value.decode("utf-8")
    except UnicodeDecodeError:
        if re.fullmatch(r"unsupported=str byte_errors=[1-9][0-9]*", facts):
            return ["unsupported=str"]
    else:
        state = "(Complete|Recovered|Failed)"
        if re.fullmatch(f"lr={state} streaming={state}", facts):
            return facts.split()
    raise ValueError(f"invalid mutation outcome for {value.hex()}: {facts}")


def campaign(log, exe, cases, count):
    """Bound each native case, retain partial output and check the libtest result."""
    evidence_type = runpy.run_path(str(ROOT / "scripts/run-required-test.py"))["TestEvidence"]
    image = digest(exe)
    print(f"target={MUTATION_TEST} expected={count} sha256={image}", file=log)
    started = time.monotonic()
    executed = 0
    unique = set()
    totals = Counter()
    for value in cases:
        remaining = 180 - (time.monotonic() - started)
        if remaining < 0.001 or len(value) > MAX_BYTES or executed == count:
            raise ValueError("mutation case or runtime budget exceeded")
        print(f"case={executed} hex={value.hex()}", file=log)
        offset = log.tell()
        run(log, ["timeout", "-k", "1s", f"{min(2, remaining):.6f}s",
                  "prlimit", "--as=1073741824", "--core=0", "--", "env",
                  f"ADZE_1071_CASE={value.hex()}", exe, "--test-threads=1", "--nocapture"])
        log.seek(offset)
        # Feed original bytes to the same guard as the fixed suites.
        # Text mode would turn an incomplete trailing CR into a full line.
        raw = log.buffer.read()
        evidence = evidence_type(expected_tests=1)
        evidence.feed(raw)
        if error := evidence.finish():
            raise ValueError(error)
        totals.update(outcome(raw.decode("utf-8"), value))
        unique.add(value)
        executed += 1
    elapsed = time.monotonic() - started
    if elapsed > 180 or not executed or executed != count or digest(exe) != image:
        raise ValueError("mutation case count, budget or executable changed")
    print(f"observed={executed} distinct={len(unique)} elapsed={elapsed:.3f}s "
          f"outcomes={json.dumps(totals, sort_keys=True)}", file=log)


def original_hex(text):
    if re.fullmatch(r"(?:[0-9a-fA-F]{2}){0,16}", text) is None:
        raise argparse.ArgumentTypeError("supply up to 16 original bytes in hex")
    return bytes.fromhex(text)


def mutation_count(text):
    value = int(text)
    if not 4 <= value <= 2048:
        raise argparse.ArgumentTypeError("select 4 to 2048 mutations")
    return value


def replay(output, offline, count=None, case=None, seed=1071):
    selected = count is not None or case is not None
    suites = {MUTATION_TEST: 1} if selected else SUITES
    output.mkdir(parents=True, exist_ok=False)
    with (output / "replay.log").open("w+", encoding="utf-8", buffering=1) as log:
        run(log, ["git", "rev-parse", "HEAD", "HEAD^{tree}"])
        run(log, ["git", "status", "--short"])
        run(log, ["rustc", "-vV"])
        run(log, ["cargo", "-V"])
        print("profile=test requested_sanitizer=none", file=log)
        print(f"PROPTEST_RNG_SEED={os.environ['PROPTEST_RNG_SEED']}", file=log)
        initial = corpus()
        print(f"corpus_sha256={initial} lock_sha256={digest(ROOT / 'Cargo.lock')}", file=log)
        command = ["cargo", "test", "--locked", "-p", "adze", "--features", ",".join(FEATURES)]
        if offline:
            command.append("--offline")
        for target in suites:
            command.extend(["--test", target])
        with (output / "build.jsonl").open("w+b") as build:
            run(log, ["timeout", "-k", "10s", "1200s", *command, "--no-run",
                      "--message-format=json-render-diagnostics"], stdout=build)
            build.seek(0)
            binaries = artifacts(build, suites)

        if selected:
            if case is not None:
                cases, count = [case], 1
            else:
                print(f"rng=Random seed={seed} python={sys.version}", file=log)
                cases = mutations(count, seed)
            campaign(log, binaries[MUTATION_TEST], cases, count)
            if corpus() != initial:
                raise RuntimeError("corpus changed")
            print(f"complete cases={count}", file=log)
            return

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
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--mutations", type=mutation_count, help="run 4 to 2048 generated cases")
    mode.add_argument("--case", type=original_hex, help="replay up to 16 original bytes in hex")
    parser.add_argument("--seed", type=int, help="mutation RNG seed (default 1071)")
    args = parser.parse_args()
    if args.seed is not None and args.mutations is None:
        parser.error("--seed requires --mutations")
    os.environ["PROPTEST_RNG_SEED"] = "1071"
    try:
        replay(args.output.resolve(), args.offline, args.mutations, args.case,
               1071 if args.seed is None else args.seed)
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Replay did not complete. {error}\n")
    print(f"Replay passed. See {args.output / 'replay.log'}")
