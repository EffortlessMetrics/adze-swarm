#!/usr/bin/env bash
# Keep the existing entry point for scripts, contributors and just cookbook.
set -euo pipefail
exec python3 "$(dirname -- "${BASH_SOURCE[0]}")/check-cookbook.py"
