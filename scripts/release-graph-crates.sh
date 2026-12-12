#!/usr/bin/env bash
# Print the complete, ordered release graph or fail without emitting a prefix.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

graph="$(cargo run --locked -q -p xtask -- print-release-graph "$@")"
# Native Windows tools can write CRLF even when invoked from Git Bash.
mapfile -t crates <<<"$graph"
declare -A seen=()
for i in "${!crates[@]}"; do
  crate="${crates[$i]%$'\r'}"
  if [[ ! "$crate" =~ ^[A-Za-z0-9_-]+$ ]]; then
    echo "Invalid or empty crate name in the release graph" >&2
    exit 1
  fi
  if [[ -n "${seen[$crate]+x}" ]]; then
    echo "Duplicate crate in release graph: $crate" >&2
    exit 1
  fi
  seen["$crate"]=1
  crates[$i]="$crate"
done
printf '%s\n' "${crates[@]}"
