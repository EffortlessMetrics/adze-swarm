#!/usr/bin/env bash
# Cargo runs this in place of each test binary when ci-supported.sh runs
# one shard. Every shard builds the same packages, so features unify as in
# an unsharded run, and only the owning shard starts the binary.
# `tests-core` is defined as everything outside `tests-tool`, so a new
# package cannot fall between the shards.
set -euo pipefail

shard="${ADZE_TEST_SHARD:?}"
package="${CARGO_PKG_NAME:?}"
case "$shard" in
  tests-tool) [[ "$package" == adze-tool ]] && owned=true || owned=false ;;
  tests-core) [[ "$package" != adze-tool ]] && owned=true || owned=false ;;
  *) printf 'Unknown test shard: %s\n' "$shard" >&2; exit 2 ;;
esac

if [[ "$owned" == false ]]; then
  printf 'Not in shard %s: %s %s\n' "$shard" "$package" "${1##*/}"
  exit 0
fi

# Tests start their own Cargo builds, which must run every test binary.
unset ADZE_TEST_SHARD
for name in $(compgen -e | grep -E '^CARGO_TARGET_.*_RUNNER$' || true); do
  unset "$name"
done
exec "$@"
