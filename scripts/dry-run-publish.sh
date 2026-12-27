#!/usr/bin/env bash
# Package the whole release graph and build every crate from its archive.
# Nothing is uploaded, so this works before any of the versions are published.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
RELEASE_SURFACE_MODE="${RELEASE_SURFACE_MODE:-fixed}"
export RELEASE_SURFACE_MODE
export STRICT_PUBLISH_SURFACE="${STRICT_PUBLISH_SURFACE:-0}"
export PACKAGE_BOUNDARY_RELEASE_GATE="${PACKAGE_BOUNDARY_RELEASE_GATE:-1}"

# Take no arguments. Cargo options such as --no-verify or --list would succeed
# without building the archives that this script reports on.
if [[ $# -ne 0 ]]; then
  echo "Usage: $0" >&2
  exit 1
fi

cd "$ROOT_DIR"
"${SCRIPT_DIR}/validate-release-surface.sh"

surface="$("${SCRIPT_DIR}/release-surface.sh")"
packages=()
while IFS= read -r crate; do
  if [[ -n "$crate" ]]; then
    packages+=(-p "$crate")
  fi
done <<<"$surface"
if [[ ${#packages[@]} -eq 0 ]]; then
  echo "Release crate list is empty." >&2
  exit 1
fi

# Selecting the crates together lets Cargo resolve unpublished siblings from
# the archives it just built. One crate at a time would look for them on
# crates.io. --registry is needed because some manifests say `publish = true`
# and others `publish = ["crates-io"]`.
#
# Run outside the checkout. Its .cargo/config.toml patches adze-tool to the
# source tree, which would let adze-cli build without the packaged adze-tool.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${ROOT_DIR}/target}"
if [[ "$CARGO_TARGET_DIR" != /* && ! "$CARGO_TARGET_DIR" =~ ^[A-Za-z]: ]]; then
  CARGO_TARGET_DIR="${ROOT_DIR}/${CARGO_TARGET_DIR}"
fi
RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)}"
export RUSTUP_TOOLCHAIN
outside="$(mktemp -d)"
trap 'rm -rf "$outside"' EXIT
cd "$outside"
# TMPDIR can point into the checkout, where Cargo would still find that config.
case "$(pwd -P)/" in
  "$(cd "$ROOT_DIR" && pwd -P)"/*)
    echo "Error: set TMPDIR to a directory outside the checkout." >&2
    exit 1
    ;;
esac
cargo package --locked --registry crates-io \
  --manifest-path "${ROOT_DIR}/Cargo.toml" "${packages[@]}"

echo "=== Packaged and built $(( ${#packages[@]} / 2 )) crates from their archives ==="
