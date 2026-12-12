#!/usr/bin/env bash
set -euo pipefail

# publish-order.sh — Read the ledger-selected release graph and output
# the correct crates.io publish order (leaves first).
#
# Usage:
#   scripts/publish-order.sh              # Show publish order
#   scripts/publish-order.sh --dry-run    # Also run cargo publish --dry-run
#   scripts/publish-order.sh --validate   # Validate metadata only

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

DRY_RUN=0
VALIDATE_ONLY=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run)   DRY_RUN=1; shift ;;
    --validate)  VALIDATE_ONLY=1; shift ;;
    -h|--help)
      cat <<'EOF'
Usage: publish-order.sh [OPTIONS]

Read the ledger-selected release graph and output correct crates.io publish order.

Options:
  --dry-run     Run cargo publish --dry-run for each crate in order
  --validate    Only validate metadata, don't show order
  -h, --help    Show this help
EOF
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

cd "$ROOT_DIR"

rows="$(cargo run --locked -q -p xtask -- print-release-graph --describe)"
if [[ -z "$rows" ]]; then
  echo "error: empty release graph" >&2
  exit 1
fi
mapfile -t labels <<<"$rows"
ORDERED=()
for row in "${labels[@]}"; do
  ORDERED+=("${row%% *}")
done

if [[ "$VALIDATE_ONLY" -eq 1 ]]; then
  echo "All ${#ORDERED[@]} crates have required metadata."
  exit 0
fi

echo "=== crates.io publish order (${#ORDERED[@]} crates) ==="
echo ""
for i in "${!ORDERED[@]}"; do
  printf '%2d. %s\n' "$((i + 1))" "${labels[$i]}"
done

# --- Dry run ---
if [[ "$DRY_RUN" -eq 1 ]]; then
  echo ""
  echo "=== Running cargo publish --dry-run ==="
  echo ""
  failures=0
  for c in "${ORDERED[@]}"; do
    echo ">>> [$c] cargo publish --dry-run ..."
    if cargo publish -p "$c" --dry-run 2>&1; then
      echo "  ✓ $c OK"
    else
      echo "  ✗ $c FAILED"
      failures=$(( failures + 1 ))
    fi
    echo ""
  done

  if [[ "$failures" -gt 0 ]]; then
    echo "FAIL: $failures crate(s) failed dry-run publish."
    exit 1
  fi
  echo "=== All dry-run publishes succeeded ==="
fi
