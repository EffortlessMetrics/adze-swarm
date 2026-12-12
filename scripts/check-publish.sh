#!/usr/bin/env bash
# Check release metadata and cargo package --list, optionally for one crate.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
exec cargo run --locked -q -p xtask -- check-publishable "$@"
