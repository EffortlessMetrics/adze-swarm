#!/usr/bin/env bash
# Build the reviewed upstream source outside the Adze workspace. Run from
# the Adze root so cargo-allow reads this repository's spec-system profile.
set -euo pipefail

if [[ "$#" != 0 && ( "$#" != 2 || "$1" != explain ) ]]; then
  echo "Usage: scripts/spec-system.sh [explain ARTIFACT_OR_REQUIREMENT_OR_SLICE_ID]" >&2
  exit 2
fi

cd "$(git rev-parse --show-toplevel)"
out="$PWD/target/cargo-allow"
if [[ "$#" == 0 ]]; then
  # A failed bootstrap must not leave a previous successful graph for upload.
  rm -f "$out/spec-graph.json" "$out/spec-graph-worklist.json" \
    "$out/doctor.txt" "$out/spec-system.json" "$out/spec-system.md" "$out/spec-system-worklist.json"
fi
# Check before every dispatch and keep explain JSON clean on stdout.
python3 scripts/spec_system_ledger.py >&2
revision=0d7c1778b09bbdfeca9d5087acc69b46cbf83602
upstream=https://github.com/EffortlessMetrics/cargo-allow.git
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
toolchain=$(python3 -c 'import tomllib; print(tomllib.load(open("rust-toolchain.toml", "rb"))["toolchain"]["channel"])')
(
  scripts="$PWD/scripts"
  build_dir=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/adze-spec-build-XXXXXXXX")
  trap 'rmdir "$build_dir"' EXIT
  cd "$build_dir"
  export RUSTUP_TOOLCHAIN="$toolchain" ADZE_CARGO_ALLOW_REVISION="$revision"
  # RUSTUP_TOOLCHAIN only takes effect through the rustup shims. When cargo
  # resolves to a system binary instead, the build below fails with a
  # misleading manifest error (for example `resolver` setting `3` from an
  # old cargo), so refuse here with the actual requirement.
  resolved=$(cargo --version | awk '{print $2}')
  if [[ "$resolved" != "$toolchain" ]]; then
    echo "spec-system: this script needs Rust $toolchain (from rust-toolchain.toml) via the rustup shims, but cargo resolved to $resolved. Install rustup and the $toolchain toolchain, or put the rustup shims first on PATH." >&2
    exit 1
  fi
  # --target-dir alone leaves intermediates under a configured build-dir.
  # The adapter must link only artifacts from this pinned checkout.
  CARGO_BUILD_BUILD_DIR="$tree/target" \
  CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_OPT_LEVEL=0 \
    cargo build --locked --manifest-path "$tree/Cargo.toml" --target-dir "$tree/target" \
      -p cargo-allow --bin cargo-allow --message-format=json-render-diagnostics |
    python3 "$scripts/build_spec_graph.py" "$tree" "$out"
)
tool="$tree/target/debug/cargo-allow"
printf 'cargo-allow source %s\n' "$revision" >&2
"$tool" --version >&2

graph=(python3 scripts/spec_graph.py "$revision")
if [[ "$#" == 2 ]]; then
  case "$2" in
    *'#'*|adze.slice.*) "${graph[@]}" --explain "$2" ;;
    ADZE-SPEC-*) "$tool" explain "$2" --profile spec-system --format json |
      "${graph[@]}" --explain "$2" --artifact ;;
    *) "$tool" explain "$2" --profile spec-system --format json ;;
  esac
  exit
fi

"$tool" doctor --profile spec-system | tee "$out/doctor.txt"
for format in json markdown; do
  suffix="$format"
  if [[ "$format" == markdown ]]; then suffix=md; fi
  "$tool" check --profile spec-system --mode audit --format "$format" --output "$out/spec-system.$suffix"
done
"$tool" worklist --profile spec-system --format json --output "$out/spec-system-worklist.json"
# Keep both reports when one inventory fails. Neither result can turn the
# other into a successful run.
status=0
python3 scripts/spec_system_ledger.py --reports "$out" || status=$?
"${graph[@]}" || status=$?
exit "$status"
