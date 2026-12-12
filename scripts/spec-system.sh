#!/usr/bin/env bash
# Build the reviewed upstream source outside the Adze workspace. Run from
# the Adze root so cargo-allow reads this repository's spec-system profile.
set -euo pipefail

if [[ "$#" != 0 && ( "$#" != 2 || "$1" != explain ) ]]; then
  echo "Usage: scripts/spec-system.sh [explain ARTIFACT_ID_OR_REQUIREMENT_ID]" >&2
  exit 2
fi

cd "$(git rev-parse --show-toplevel)"
# Check before every dispatch and keep explain JSON clean on stdout.
python3 scripts/spec_system_ledger.py >&2
revision=0d7c1778b09bbdfeca9d5087acc69b46cbf83602
upstream=https://github.com/EffortlessMetrics/cargo-allow.git
out="$PWD/target/cargo-allow"
mkdir -p "$out"
tree="${ADZE_CARGO_ALLOW_SOURCE:-$out/source-$revision}"
if [[ ! -e "$tree" && -z "${ADZE_CARGO_ALLOW_SOURCE:-}" ]]; then
  checkout=$(mktemp -d "$out/fetch-XXXXXXXX")
  git init --quiet "$checkout"
  git -C "$checkout" fetch --quiet --depth=1 --no-tags "$upstream" "$revision"
  git -C "$checkout" checkout --quiet --detach "$revision"
  mv "$checkout" "$tree"
fi
tree="$(cd "$tree" && pwd -P)"
actual="$(git -C "$tree" rev-parse HEAD)"
changes="$(git -C "$tree" status --porcelain --untracked-files=all)"
if [[ "$actual" != "$revision" || -n "$changes" || "$(git -C "$tree" rev-parse --show-prefix)" != "" ]]; then
  echo "Expected a clean cargo-allow checkout at $revision in $tree" >&2
  exit 1
fi

# Use Adze's pinned Rust version. Cargo discovers config from its working
# directory, so build outside the Adze checkout and its workspace patches.
run_dir=$(mktemp -d "$out/compile-XXXXXXXX")
trap 'rm -f "$run_dir"/{artifacts.jsonl,adze-spec-graph}; rmdir "$run_dir"' EXIT
toolchain=$(python3 -c 'import tomllib; print(tomllib.load(open("rust-toolchain.toml", "rb"))["toolchain"]["channel"])')
(
  build_dir=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/adze-spec-build-XXXXXXXX")
  trap 'rmdir "$build_dir"' EXIT
  cd "$build_dir"
  RUSTUP_TOOLCHAIN="$toolchain" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_OPT_LEVEL=0 \
    cargo build --locked --manifest-path "$tree/Cargo.toml" --target-dir "$tree/target" -p cargo-allow --bin cargo-allow \
      --message-format=json-render-diagnostics > "$run_dir/artifacts.jsonl"
)
tool="$tree/target/debug/cargo-allow"
printf 'cargo-allow source %s\n' "$revision" >&2
"$tool" --version >&2

graph_args=("$tree" "$run_dir/artifacts.jsonl" "$out/requirements.json")
if [[ "$#" == 2 && "$2" == *"#"* ]]; then
  graph_args+=(--explain "$2")
fi
RUSTUP_TOOLCHAIN="$toolchain" python3 scripts/spec_requirement_graph.py "${graph_args[@]}"
if [[ "$#" == 2 ]]; then
  if [[ "$2" == *"#"* ]]; then exit 0; fi
  "$tool" explain "$2" --profile spec-system --format json
  exit 0
fi

python3 scripts/spec_requirement_tests.py "$run_dir/adze-spec-graph"
"$tool" doctor --profile spec-system | tee "$out/doctor.txt"
for format in json markdown; do
  suffix="$format"
  if [[ "$format" == markdown ]]; then suffix=md; fi
  "$tool" check --profile spec-system --mode audit --format "$format" --output "$out/spec-system.$suffix"
done
"$tool" worklist --profile spec-system --format json --output "$out/spec-system-worklist.json"
python3 scripts/spec_system_ledger.py --reports "$out"
