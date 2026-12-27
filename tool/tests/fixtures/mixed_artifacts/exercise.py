#!/usr/bin/env python3
"""Build C artifacts and execute the opportunistic Rust parser together.

The consumer has no local pure-rust feature; the runtime enables pure-rust.
Run: python3 tool/tests/fixtures/mixed_artifacts/exercise.py
All Cargo operations are offline; retained inputs/logs/receipt are printed.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

REPO = Path(__file__).resolve().parents[4]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--target-dir", type=Path, help="optional explicitly owned Cargo target to reuse")
args = parser.parse_args()
PROOF = Path(tempfile.mkdtemp(prefix="adze-mixed-artifacts-"))
args.target_dir = args.target_dir or PROOF / "target"
(PROOF / "src").mkdir()
(PROOF / "Cargo.toml").write_text(f'''[package]
name = "mixed-artifact-consumer"
version = "0.0.0"
edition = "2024"
publish = false
[workspace]
[dependencies]
adze = {{ path = {json.dumps(str(REPO / "runtime"))}, default-features = false, features = ["pure-rust"] }}
[build-dependencies]
adze-tool = {{ path = {json.dumps(str(REPO / "tool"))} }}
''')
(PROOF / "build.rs").write_text('''fn main() -> Result<(), Box<dyn std::error::Error>> {
    assert!(std::env::var_os("CARGO_FEATURE_PURE_RUST").is_none());
    assert!(std::env::var_os("ADZE_USE_PURE_RUST").is_none());
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    adze_tool::try_build_parsers(std::path::Path::new("src/lib.rs"))?;
    Ok(())
}
''')
(PROOF / "src/lib.rs").write_text('''#[adze::grammar("mixed_artifact_fixture")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Word {
        #[adze::leaf(text = "hello")]
        pub value: (),
    }
}
''')
(PROOF / "src/main.rs").write_text('''use mixed_artifact_consumer::grammar::{Word, parse};
fn main() {
    assert_eq!(parse("hello").expect("exact selected value"), Word { value: () });
    assert!(parse("goodbye").is_err());
    println!("mixed-artifact-word=hello");
}
''')
env = {k: v for k, v in os.environ.items() if k not in ("ADZE_USE_PURE_RUST", "CARGO_FEATURE_PURE_RUST")}
env.update(CARGO_NET_OFFLINE="true", CARGO_TARGET_DIR=str(args.target_dir), CARGO_INCREMENTAL="0",
           CARGO_BUILD_JOBS=env.get("CARGO_BUILD_JOBS", "2"), CARGO_PROFILE_DEV_DEBUG="0",
           ADZE_EMIT_ARTIFACTS="true")
receipt = {"source": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=REPO, text=True).strip(),
           "proof": str(PROOF), "target": str(args.target_dir), "offline": True,
           "caller_features": [], "runtime_features": ["pure-rust"], "emit_artifacts": True}
print(PROOF, flush=True)
for stage, argv in [("lock", ["cargo", "generate-lockfile", "--offline"]),
                    ("build", ["cargo", "build", "--offline", "--locked", "--message-format=json"])]:
    result = subprocess.run(argv, cwd=PROOF, env=env, capture_output=True, text=True, timeout=240)
    (PROOF / (stage + ".stdout")).write_text(result.stdout)
    (PROOF / (stage + ".stderr")).write_text(result.stderr)
    receipt[stage] = {"argv": argv, "exit": result.returncode}
    (PROOF / "receipt.json").write_text(json.dumps(receipt, indent=2))
    if result.returncode:
        print(result.stderr, flush=True)
        for line in result.stdout.splitlines():
            try:
                record = json.loads(line)
            except ValueError:
                continue
            if record.get("reason") == "compiler-message" and record["message"]["level"] == "error":
                print(record["message"].get("rendered", record["message"]["message"]), flush=True)
        raise SystemExit(result.returncode)
records = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("{")]
executable = next(r["executable"] for r in records if r.get("executable") and r["target"]["name"] == "mixed-artifact-consumer")
out_dir = next(Path(r["out_dir"]) for r in records if r.get("reason") == "build-script-executed" and "mixed-artifact-consumer" in r["package_id"])
grammar = out_dir / "grammar_mixed_artifact_fixture"
owned = ["parser.c", "mixed_artifact_fixture.json", "tree_sitter/parser.h",
         "parser_mixed_artifact_fixture.rs", "grammar.ir.json", "NODE_TYPES.json"]
receipt["artifacts"] = {name: hashlib.sha256((grammar / name).read_bytes()).hexdigest() for name in owned}
result = subprocess.run([executable], cwd=PROOF, env=env, capture_output=True, text=True, timeout=30)
(PROOF / "run.stdout").write_text(result.stdout); (PROOF / "run.stderr").write_text(result.stderr)
receipt["run"] = {"exit": result.returncode, "stdout": result.stdout.strip()}
assert result.returncode == 0 and result.stdout.strip() == "mixed-artifact-word=hello", receipt["run"]
(PROOF / "receipt.json").write_text(json.dumps(receipt, indent=2))

# Rebuild in the same Cargo destination. Both generators understand the
# compound pattern. Only the C generator accepts the long one, because the
# optional Rust generator limits the automaton size. include! must fail
# even though the Rust file for the old grammar is still in OUT_DIR.
def rebuild(stage, argv, success=True):
    result = subprocess.run(argv, cwd=PROOF, env=env, capture_output=True, text=True, timeout=240)
    (PROOF / (stage + ".stdout")).write_text(result.stdout)
    (PROOF / (stage + ".stderr")).write_text(result.stderr)
    receipt[stage] = {"argv": argv, "exit": result.returncode, "stdout": result.stdout.strip()}
    (PROOF / "receipt.json").write_text(json.dumps(receipt, indent=2))
    assert (result.returncode == 0) == success, (stage, result.stdout, result.stderr)
    return result


source = PROOF / "src/lib.rs"
main = PROOF / "src/main.rs"
word = source.read_text()
original_main = main.read_text()
compound = "[0-9a-f]+(-[0-9a-f]+)*"
pattern = r"\p{L}{99}"
long_word = "é" * 99
c_grammar = word.replace('text = "hello"', f'pattern = r"{pattern}"')
with tempfile.NamedTemporaryFile(dir=grammar, delete=False) as keep:
    keep.write(b"unrelated")
sentinel = Path(keep.name)
run = ["cargo", "run", "--offline", "--locked"]
source.write_text(word.replace('text = "hello"', f'pattern = "{compound}"'))
main.write_text(original_main.replace("hello", "a-b"))
accepted = rebuild("compound", run)
assert "unsupported lexical pattern" not in accepted.stderr, accepted.stderr
assert accepted.stdout.strip() == "mixed-artifact-word=a-b"

source.write_text(c_grammar)
bad = rebuild("edited", ["cargo", "build", "--offline", "--locked"], success=False)
for diagnostic in ["optional pure-Rust parser", "unsupported lexical pattern", pattern,
                   "Rust parser for mixed_artifact_fixture is unavailable"]:
    assert diagnostic in bad.stderr, bad.stderr
module = grammar / "parser_mixed_artifact_fixture.rs"
assert "compile_error!" in module.read_text()
assert (grammar / "parser.c").stat().st_size
assert sentinel.read_text() == "unrelated"

source.write_text(word.replace("hello", "repaired"))
main.write_text(original_main.replace("hello", "repaired").replace("goodbye", "hello"))
fixed = rebuild("repaired", run)
assert fixed.stdout.strip() == "mixed-artifact-word=repaired"
assert "compile_error!" not in module.read_text()
assert sentinel.read_text() == "unrelated"

# Now execute the very same refused grammar through C alone.
manifest = PROOF / "Cargo.toml"
manifest.write_text(manifest.read_text().replace('["pure-rust"]', '["tree-sitter-standard"]'))
source.write_text(c_grammar)
main.write_text(original_main.replace("hello", long_word))
rebuild("c-lock", ["cargo", "generate-lockfile", "--offline"])
native = rebuild("c-only", run)
assert "unsupported lexical pattern" in native.stderr, native.stderr
assert native.stdout.strip() == f"mixed-artifact-word={long_word}"
print(PROOF / "receipt.json", flush=True)
