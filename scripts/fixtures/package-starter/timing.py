"""Measure a locked, installed starter. Gate each sample on the actual parser."""

from functools import partial
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import statistics

FIXTURE = Path(__file__).with_name("timing.rs")
INPUT = "9 - 2"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def build_report(stdout, project, phase, previous):
    """Bind Cargo's freshness observations to the executable we actually run."""
    messages = [json.loads(line) for line in stdout.splitlines()]
    require(messages and messages[-1]["reason"] == "build-finished" and messages[-1]["success"] is True
            and all(m["reason"] != "build-finished" for m in messages[:-1]), f"{phase}: incomplete build")
    artifacts = [m for m in messages if m["reason"] == "compiler-artifact"]
    example = "timing" if phase == "probe" else "parse"
    target = project / "target"
    binary = target / "debug/examples" / (example + (".exe" if os.name == "nt" else ""))
    products = set()
    selected = {}
    for item in artifacts:
        paths = [Path(name) for name in item["filenames"]]
        require(type(item["fresh"]) is bool and paths and len(set(paths)) == len(paths)
                and all(p.is_relative_to(target) and ".." not in p.parts for p in paths)
                and products.isdisjoint(paths), f"{phase}: malformed or repeated artifact")
        products.update(paths)
        if Path(item["manifest_path"]) != project / "Cargo.toml":
            continue
        kind = item["target"]["kind"]
        if kind == ["custom-build"]:
            continue
        name = item["target"]["name"]
        profile = item["profile"]
        require(name not in selected and (name, kind) in (("calc", ["lib"]), (example, ["example"]))
                and item["features"] == ["default", "pure-rust"] and profile["opt_level"] == "0"
                and profile["debug_assertions"] is True and profile["test"] is False,
                f"{phase}: unexpected starter target or profile")
        if name == example:
            require(item["executable"] and Path(item["executable"]) == binary and binary in paths
                    and binary.is_file() and binary.resolve() == binary,
                    f"{phase}: expected the built {example} example")
        selected[name] = item["fresh"]

    require(selected == {"calc": phase in ("warm", "probe"), example: phase == "warm"},
            f"{phase}: wrong starter artifacts or freshness")
    fresh = sum(item["fresh"] for item in artifacts)
    inventory = digest(json.dumps(sorted(p.relative_to(target).as_posix() for p in products)).encode())
    image = digest(binary.read_bytes())
    if phase == "cold":
        require(fresh == 0, "cold: reused a previous build")
    if phase in ("warm", "edited"):
        require(inventory == previous["inventory_sha256"] and len(artifacts) == previous["artifacts"],
                f"{phase}: build inventory changed")
        if phase == "warm":
            require(fresh == len(artifacts) and image == previous["binary_sha256"],
                    "warm: expected a complete cache hit and identical example")
        else:
            require(image != previous["binary_sha256"], "edited: still running the original example")
    return binary, dict(artifacts=len(artifacts), fresh=fresh, inventory_sha256=inventory, binary_sha256=image)


def parse_samples(stdout, stderr):
    lines = stdout.splitlines()
    require(not stderr and len(lines) == 30 and all(re.fullmatch(rb"[1-9][0-9]*", v) for v in lines),
            "expected 30 positive parse durations without diagnostics")
    values = [int(line) for line in lines]
    return dict(input=INPUT, input_sha256=digest(INPUT.encode()), warmups=3, samples_ns=values,
                median_ns=statistics.median(values), stdev_ns=statistics.stdev(values))


def environment():
    facts = dict(system=platform.system(), kernel=platform.release(), arch=platform.machine(),
                 cpu=platform.processor() or None, logical_cpus=os.cpu_count())
    # Host totals and cgroup limits describe different resources in a container.
    for path, key in (("/proc/cpuinfo", "cpu"), ("/proc/meminfo", "host_memory"),
                      ("/sys/fs/cgroup/cpu.max", "cpu_quota"), ("/sys/fs/cgroup/memory.max", "memory_limit")):
        try:
            value = Path(path).read_text().strip()
        except (OSError, UnicodeError):
            continue
        if key in ("cpu", "host_memory"):
            field = "model name" if key == "cpu" else "MemTotal"
            value = next((line.partition(":")[2].strip() for line in value.splitlines()
                          if line.partition(":")[0].strip() == field), None)
        if value:
            facts[key] = value
    return facts


def exercise(out, starter, extension, files, run, expected_parse, precedence, subtraction):
    journal = []
    command = partial(run, journal=journal)
    project = out / "timing/calc"
    project.mkdir(parents=True)

    def write(path, data):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        files[path] = data

    for name, data in starter.items():
        write(project / name, data)
    grammar = project / "src/grammar.rs"
    require(not (project / "target").exists() and files[grammar] != extension,
            "expected a fresh target and a grammar change")
    builds = {}
    previous = None
    for phase in ("cold", "warm", "edited", "probe"):
        if phase == "edited":
            write(grammar, extension)
        if phase == "probe":
            write(project / "examples/timing.rs", FIXTURE.read_bytes())
        label = f"timing-{phase}"
        example = "timing" if phase == "probe" else "parse"
        argv = ["cargo", "--config", "build.build-dir='target'", "build", "--locked", "--offline",
                "--target-dir", "target", "--example", example, "--message-format", "json"]
        stdout, _ = command(label, argv, cwd=project, timed=phase != "probe")
        binary, report = build_report(stdout, project, phase, previous)
        if phase == "probe":
            samples = parse_samples(*command("timing-repeat", [str(binary)], cwd=project))
        else:
            report.update(wall_ns=journal[-1]["wall_ns"], grammar_sha256=digest(files[grammar]))
            builds[phase] = report
            previous = report
            for case, source, result in (("precedence", "1 + 2 * 3", precedence),
                                         ("subtraction", INPUT, subtraction if phase == "edited" else None)):
                output, errors = command(f"{label}-{case}", [str(binary), source],
                                         status=1 if result is None else 0, cwd=project)
                expected_parse(source, output, errors, result)
        require(digest(binary.read_bytes()) == report["binary_sha256"], f"{phase}: executable changed")
    return dict(commands=journal, environment=environment(), profile="dev", features=["default", "pure-rust"],
                jobs=1, incremental=False, debug=0, starter={k.as_posix(): digest(v) for k, v in starter.items()},
                builds=builds, repeated_parse=samples, probe=report, helper=digest(FIXTURE.read_bytes()))
