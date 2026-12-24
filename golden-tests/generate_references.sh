#!/usr/bin/env bash
# Preserve the old entry point without writing Tree-sitter output over Adze trees.
set -euo pipefail
script_dir="$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
exec python3 -B "$script_dir/references.py" "$@"
