#!/usr/bin/env bash
set -euo pipefail

mode="${1:-default}"  # default | c2rust

# Check for jq availability
command -v jq >/dev/null 2>&1 || {
  echo "Error: jq is required for clippy checks"
  echo "Install it via: apt-get install jq (Linux) | brew install jq (macOS) | choco install jq (Windows)"
  exit 2
}

# Get workspace packages - use package names from packages array filtered by workspace membership
PKGS=$(cargo metadata --format-version 1 | jq -r '
  .workspace_members as $members |
  .packages[] |
  select(.id as $id | $members[] | contains($id)) |
  .name' | tr -d '\r')

# Get packages that define tree-sitter-c2rust feature
C2RUST_PKGS=""
if [ "$mode" = "c2rust" ]; then
  C2RUST_PKGS=$(cargo metadata --format-version 1 \
    | jq -r '.packages[] | select(.features["tree-sitter-c2rust"]) | .name' \
    | tr -d '\r' \
    | tr '\n' ',' \
    | sed 's/,$//')
fi

# Helper function for error reporting
fail_clippy() {
  local pkg="$1"
  local features="$2"
  local cmd="$3"
  echo "✖ Clippy failed for package: $pkg ($features)"
  echo "  To reproduce: $cmd"
  exit 1
}

# Track if we ran any checks
ran_checks=false

# Run clippy on each package
for p in $PKGS; do
  if [ "$mode" = "default" ]; then
    echo "  clippy (default): $p"
    cmd=(cargo clippy -q -p "$p" --all-targets --no-deps -- -D warnings)
    "${cmd[@]}" || fail_clippy "$p" "default features" "$(printf '%q ' "${cmd[@]}")"
    ran_checks=true
  elif [ "$mode" = "c2rust" ]; then
    # Only run c2rust checks on packages that define the feature
    case ",$C2RUST_PKGS," in 
      *,"$p",*) 
        echo "  clippy (c2rust): $p"
        # --all-targets would add dev-dependencies, which turn pure-rust back on
        # and hide code that only that backend uses.
        cmd=(cargo clippy -q -p "$p" --lib --no-default-features --features tree-sitter-c2rust --no-deps -- -D warnings)
        "${cmd[@]}" || fail_clippy "$p" "tree-sitter-c2rust" "$(printf '%q ' "${cmd[@]}")"
        ran_checks=true
        ;;
      *)
        echo "  skip (no c2rust feature): $p"
        ;;
    esac
  fi
done

if [ "$ran_checks" = true ]; then
  echo "✓ clippy-per-package ($mode) OK"
else
  echo "⚠ No packages were checked (none has the feature)"
fi
