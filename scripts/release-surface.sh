#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
RELEASE_GRAPH_ARTIFACT="${RELEASE_GRAPH_ARTIFACT:-${ROOT_DIR}/policy/release-graph.toml}"
RELEASE_CRATE_FILE="${RELEASE_CRATE_FILE:-${SCRIPT_DIR}/release-crates.txt}"
RELEASE_SURFACE_MODE="${RELEASE_SURFACE_MODE:-fixed}"
RELEASE_CRATE_SYNC="${RELEASE_CRATE_SYNC:-0}"

usage() {
  cat <<'EOF'
Usage: release-surface.sh [--mode fixed|auto] [--sync]

Modes:
  fixed   Read crates from policy/release-graph.toml via xtask (default)
  auto    Recompute publishable crates from workspace metadata and topo-sort them

Options:
  --sync  Write the committed release graph order to RELEASE_CRATE_FILE
          (default: scripts/release-crates.txt).
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --mode)
      if [[ $# -lt 2 ]]; then
        echo "::error::--mode requires an argument (fixed|auto)." >&2
        exit 1
      fi
      RELEASE_SURFACE_MODE="$2"
      shift 2
      ;;
    --sync)
      RELEASE_CRATE_SYNC=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "::error::Unknown argument: $1" >&2
      usage
      exit 1
      ;;
  esac
done

case "${RELEASE_SURFACE_MODE,,}" in
  fixed)
    RELEASE_SURFACE_MODE="fixed"
    ;;
  auto)
    RELEASE_SURFACE_MODE="auto"
    ;;
  *)
    echo "::error::Invalid RELEASE_SURFACE_MODE '${RELEASE_SURFACE_MODE}'. Expected fixed|auto." >&2
    exit 1
    ;;
esac

# Wait for successful enumeration before exposing names or replacing the list.
# A mapfile process substitution would hide a failing producer's exit status.
if [[ "$RELEASE_SURFACE_MODE" == "fixed" ]]; then
  if [[ ! -f "$RELEASE_GRAPH_ARTIFACT" ]]; then
    echo "::error::Missing release graph artifact: ${RELEASE_GRAPH_ARTIFACT}" >&2
    echo "::error::Run \`cargo xtask generate-release-graph\`." >&2
    exit 1
  fi
  graph="$("${SCRIPT_DIR}/release-graph-crates.sh")"
else
  graph="$("${SCRIPT_DIR}/release-graph-crates.sh" --from-workspace)"
fi
mapfile -t CRATES_TO_PUBLISH <<<"$graph"

if [[ "${RELEASE_CRATE_SYNC}" == "1" || "${RELEASE_CRATE_SYNC,,}" == "true" ]]; then
  {
    echo "# Generated from policy/release-graph.toml. Do not hand-edit."
    echo "# Regenerate: cargo xtask generate-release-graph"
    echo
    printf '%s\n' "${CRATES_TO_PUBLISH[@]}"
  } > "$RELEASE_CRATE_FILE"
fi

printf '%s\n' "${CRATES_TO_PUBLISH[@]}"
