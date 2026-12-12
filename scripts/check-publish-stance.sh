#!/usr/bin/env bash
# Read package.publish in the same TOML parser as the package-boundary check.
# Keep native paths inside Rust, including on Windows under Git Bash.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
exec cargo run --locked -q -p xtask -- check-publish-stance
