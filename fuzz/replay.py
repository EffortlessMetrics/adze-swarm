"""Build locked targets on stable Rust and replay fixed inputs without instrumentation.

Run with python3 fuzz/replay.py from any checkout. Pass --offline after fetching.
For coverage-guided runs use cargo fuzz separately.
"""

import argparse
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SAMPLES = (
    bytes(range(32)),
    b"fn parser() { let answer = 42; }",
    b"1 + 2",
    b"\x07\"a\\\"b\"",
    b"\0\0\x02",  # reduction with a shorter precedence vector
)


def build_targets(options):
    """Use Cargo's artifact messages so target-dir overrides work."""
    common = ["--locked", *options]
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--no-deps", *common], cwd=ROOT
    )
    targets = json.loads(metadata)["packages"][0]["targets"]
    expected = {t["name"] for t in targets if "bin" in t["kind"]}
    output = subprocess.check_output(
        ["cargo", "build", "--bins", "--message-format=json-render-diagnostics", *common],
        cwd=ROOT,
    )
    bins = {}
    for line in output.splitlines():
        message = json.loads(line)
        if message["reason"] == "compiler-artifact" and message["executable"]:
            bins[message["target"]["name"]] = message["executable"]
    if not bins or bins.keys() != expected:
        raise RuntimeError(f"expected {sorted(expected)}, built {sorted(bins)}")
    return bins


def replay(name, executable, samples, directory):
    # Three historic corpus directories retain the pre-consolidation suffix.
    corpus = ROOT / "corpus" / name
    if not corpus.exists():
        corpus = corpus.with_name(name + "_core")
    inputs = samples + sorted(p for p in corpus.glob("*") if p.is_file())
    run = subprocess.run(
        [executable, *inputs],
        cwd=directory,
        timeout=30,
        stderr=subprocess.STDOUT,
        stdout=subprocess.PIPE,
    )
    executions = sum(line.startswith(b"Executed ") for line in run.stdout.splitlines())
    if run.returncode or executions != len(inputs):
        raise RuntimeError(
            f"{name} exited {run.returncode} after {executions} inputs\n"
            + run.stdout.decode(errors="replace")
        )
    print(f"{name} passed {executions} inputs")
    return executions


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    targets = build_targets(["--offline"] if args.offline else [])
    with tempfile.TemporaryDirectory() as tmp:
        samples = []
        for i, contents in enumerate(SAMPLES):
            path = Path(tmp) / f"sample-{i}"
            path.write_bytes(contents)
            samples.append(path)
        count = sum(replay(k, v, samples, tmp) for k, v in sorted(targets.items()))
    print(f"{len(targets)} targets, {count} fixed inputs executed")


if __name__ == "__main__":
    main()
