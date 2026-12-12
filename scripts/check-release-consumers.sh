#!/usr/bin/env bash
# Compare complete, ordered outputs. Never accept a partial list on failure.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

graph="$(cargo run --locked -q -p xtask -- print-release-graph)"
graph="${graph//$'\r'/}"
if [[ -z "$graph" ]]; then
  echo "Release graph is empty." >&2
  exit 1
fi
helper="$(scripts/release-graph-crates.sh)"
surface="$(RELEASE_CRATE_SYNC=0 scripts/release-surface.sh --mode fixed)"
auto="$(RELEASE_CRATE_SYNC=0 scripts/release-surface.sh --mode auto)"
display="$(scripts/publish-order.sh)"
ordered="$(awk '/^[[:space:]]*[0-9]+[.] / {print $2}' <<<"$display")"
committed="$(awk '{ sub(/\r$/, "") } NF && $1 !~ /^#/ {print}' scripts/release-crates.txt)"

failures=0
compare_order() {
  if [[ "$graph" != "$2" ]]; then
    echo "Release order differs from print-release-graph in $1" >&2
    failures=$((failures + 1))
    diff -u <(printf '%s\n' "$graph") <(printf '%s\n' "$2") >&2 || return 0
  fi
}
compare_order "release-graph-crates.sh" "$helper"
compare_order "release-surface.sh fixed" "$surface"
compare_order "release-surface.sh auto" "$auto"
compare_order "publish-order.sh" "$ordered"
compare_order "release-crates.txt" "$committed"

if (( failures > 0 )); then
  echo "Release consumer convergence failed ($failures mismatches)." >&2
  exit 1
fi

mapfile -t crates <<<"$graph"
echo "Release consumer convergence check passed for ${#crates[@]} crate(s)."
