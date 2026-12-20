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
    """Bind each freshness observation to the sources and outputs of that build."""
    messages = [json.loads(line) for line in stdout.splitlines()]
    require(messages and messages[-1]["reason"] == "build-finished" and messages[-1]["success"] is True
            and all(m["reason"] != "build-finished" for m in messages[:-1]), f"{phase}: incomplete build")
    artifacts = [m for m in messages if m["reason"] == "compiler-artifact"]
    example = "timing" if phase == "probe" else "parse"
    target = project / "target"
    binary = target / "debug/examples" / (example + (".exe" if os.name == "nt" else ""))
    products = set()
    inventory = []
    selected = {}
    for item in artifacts:
        paths = [Path(name) for name in item["filenames"]]
        require(type(item["fresh"]) is bool and paths and len(set(paths)) == len(paths)
                and products.isdisjoint(paths) and all(
                    p.is_relative_to(target) and p.is_file() and p.resolve() == p for p in paths),
                f"{phase}: missing, redirected or repeated artifact")
        products.update(paths)
        # Package-specific profile settings in an ancestor can override Cargo's environment.
        profile = item["profile"]
        require(profile["opt_level"] == "0" and type(profile["debuginfo"]) is int
                and profile["debuginfo"] == 0 and profile["debug_assertions"] is True
                and profile["overflow_checks"] is True and profile["test"] is False,
                f"{phase}: unexpected dev profile for {item['target']['name']}")
        kind = item["target"]["kind"]
        if kind != ["example"]:
            # Cargo may reorder messages. Keep every source, package, setting and product
            # together, including for the extra example that reuses the edited library.
            stable = {k: v for k, v in item.items() if k != "fresh"}
            inventory.append(json.dumps(stable, sort_keys=True))
        if Path(item["manifest_path"]) != project / "Cargo.toml" or kind == ["custom-build"]:
            require(kind != ["example"], f"{phase}: foreign example")
            continue
        name = item["target"]["name"]
        source = Path(item["target"]["src_path"])
        require(name not in selected and item["features"] == ["default", "pure-rust"],
                f"{phase}: unexpected starter features or repeated target")
        if kind == ["lib"]:
            libs = [p for p in paths if p.parent == target / "debug/deps"
                    and re.fullmatch(r"libcalc-[0-9a-f]+\.rlib", p.name)]
            require(name == "calc" and source == project / "src/lib.rs" and len(libs) == 1,
                    f"{phase}: expected the generated calc library")
            library = digest(libs[0].read_bytes())
        else:
            require(kind == ["example"] and name == example and source == project / f"examples/{example}.rs"
                    and item["executable"] and Path(item["executable"]) == binary and binary in paths,
                    f"{phase}: expected the built {example} example")
        selected[name] = item["fresh"]

    require(selected == {"calc": phase in ("warm", "probe"), example: phase == "warm"},
            f"{phase}: wrong starter artifacts or freshness")
    fresh = sum(item["fresh"] for item in artifacts)
    inventory_hash = digest(json.dumps(sorted(inventory)).encode())
    image = digest(binary.read_bytes())
    if phase == "cold":
        require(fresh == 0, "cold: reused a previous build")
    else:
        require(inventory_hash == previous["inventory_sha256"], f"{phase}: build inventory changed")
        require((library != previous["library_sha256"]) == (phase == "edited"),
                f"{phase}: unexpected library reuse or replacement")
        require((image == previous["binary_sha256"]) == (phase == "warm"),
                f"{phase}: unexpected executable reuse or replacement")
        if phase == "warm":
            require(fresh == len(artifacts), "warm: expected a complete cache hit")
    return binary, dict(artifacts=len(artifacts), fresh=fresh, inventory_sha256=inventory_hash,
                        binary_sha256=image, library_sha256=library)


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
            if phase == "edited":
                # The later repair in the functional rehearsal accepts this alias.
                output, errors = command(f"{label}-alias", [str(binary), "9 ~ 2"], status=1, cwd=project)
                expected_parse("9 ~ 2", output, errors, None)
        require(digest(binary.read_bytes()) == report["binary_sha256"], f"{phase}: executable changed")
    return dict(commands=journal, environment=environment(), profile="dev", features=["default", "pure-rust"],
                jobs=1, incremental=False, debug=0, starter={k.as_posix(): digest(v) for k, v in starter.items()},
                builds=builds, repeated_parse=samples, probe=report, helper=digest(FIXTURE.read_bytes()))
