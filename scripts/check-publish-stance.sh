#!/usr/bin/env bash
# check-publish-stance.sh — Verify every workspace package declares an explicit
# Cargo `publish` key in its own manifest (no omission/inheritance-only stance).
#
# This is the PR1 (#855) metadata-truth proof. It does not compare ledger
# category with publish values; that ledger/Cargo alignment check lands in PR2.
#
# Usage:
#   ./scripts/check-publish-stance.sh
#
# Exit codes:
#   0  every workspace member has an explicit publish key
#   1  at least one member omits publish

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

RED='\033[0;31m'
GREEN='\033[0;32m'
NC='\033[0m'

PYBIN=""
for candidate in python3 python; do
  if command -v "$candidate" >/dev/null 2>&1 && "$candidate" -c 'import sys' >/dev/null 2>&1; then
    PYBIN="$candidate"
    break
  fi
done
if [[ -z "$PYBIN" ]]; then
  echo "check-publish-stance: a working python3 or python is required" >&2
  exit 1
fi

# cargo metadata on Windows emits `C:\...` manifest paths (and Windows
# Python adds CRLF line endings), which Git Bash tools cannot open and
# `echo -e` mangles (`\a` etc.). Normalize to MSYS `/c/...` form here so
# the same script works on Linux and Windows Git Bash.
mapfile -t MANIFESTS < <(
  cargo metadata --format-version 1 --no-deps \
    | "$PYBIN" -c "
import json, re, sys
data = json.load(sys.stdin)
members = set(data.get('workspace_members', []))
for pkg in data.get('packages', []):
    if pkg['id'] in members:
        path = pkg['manifest_path'].replace('\\\\', '/')
        drive = re.match(r'^([A-Za-z]):/(.*)$', path)
        if drive:
            path = '/' + drive.group(1).lower() + '/' + drive.group(2)
        sys.stdout.write(path + '\n')
"
)

if [[ ${#MANIFESTS[@]} -eq 0 ]]; then
  echo "check-publish-stance: no workspace members found" >&2
  exit 1
fi

ERRORS=0
for manifest in "${MANIFESTS[@]}"; do
  manifest="${manifest%$'\r'}"
  rel="${manifest#"$ROOT"/}"
  if [[ ! -f "$manifest" ]]; then
    printf '%bFAIL%b %s: manifest file not found\n' "$RED" "$NC" "$rel"
    ((ERRORS++)) || true
  elif ! grep -qE '^[[:space:]]*publish[[:space:]]*=' "$manifest"; then
    printf '%bFAIL%b %s: missing explicit publish key\n' "$RED" "$NC" "$rel"
    ((ERRORS++)) || true
  else
    printf '%bOK%b %s\n' "$GREEN" "$NC" "$rel"
  fi
done

echo ""
echo "checked ${#MANIFESTS[@]} workspace package(s)"

if [[ $ERRORS -gt 0 ]]; then
  printf '%b%s package(s) missing explicit publish metadata%b\n' "$RED" "$ERRORS" "$NC" >&2
  exit 1
fi

printf '%bAll workspace packages declare an explicit publish stance.%b\n' "$GREEN" "$NC"
