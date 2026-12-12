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

if ! command -v jq &>/dev/null; then
  echo "error: jq is required but not found. Install with: apt install jq" >&2
  exit 1
fi

cd "$ROOT_DIR"

graph="$("${SCRIPT_DIR}/release-graph-crates.sh")"
mapfile -t ORDERED <<<"$graph"
metadata="$(cargo metadata --locked --no-deps --format-version 1)"

# Keep the committed order. Check the resolved metadata before displaying
# the plan or starting any dry runs, including missing and extra packages.
rows="$(jq -er --arg graph "$graph" '
  ($graph | split("\n")) as $order |
  [.packages[] | select(.publish == null or .publish == true or
    (.publish | type == "array" and index("crates.io") != null))] as $public |
  if ($order | sort) != ($public | map(.name) | sort) then
    error("Cargo publishable packages differ from the release graph")
  else
    INDEX($public[]; .name) as $by_name |
    $order[] as $name | $by_name[$name] |
    if any(.description, .license, .repository; . == null or . == "") then
      error("missing description, license or repository for \($name)")
    else
      [.dependencies[]? | select(.kind != "dev" and (.optional | not))
       | .name | select($by_name[.] != null)] | unique |
      if any(.[]; . as $dep | ($order | index($dep)) >= ($order | index($name))) then
        error("release graph puts \($name) before a dependency")
      else
        (if length == 0 then "no workspace deps" else "depends on: " + join(", ") end) as $deps |
        "\($name) v\($by_name[$name].version) (\($deps))"
      end
    end
  end
' <<<"$metadata")"

if [[ "$VALIDATE_ONLY" -eq 1 ]]; then
  echo "All ${#ORDERED[@]} crates have required metadata."
  exit 0
fi

echo "=== crates.io publish order (${#ORDERED[@]} crates) ==="
echo ""
mapfile -t labels <<<"$rows"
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
