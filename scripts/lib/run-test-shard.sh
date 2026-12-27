#!/usr/bin/env bash
# Cargo runs this in place of each test binary when ci-supported.sh runs
# one shard. Every shard builds the same packages, so features unify as in
# an unsharded run, and only the owning shard starts the binary.
# `tests-core` is defined as everything outside `tests-tool`, so a new
# package cannot fall between the shards.
#
# A test file that executes no test fails its shard, unless
# feature-gated-tests.txt says which `tests-features` run executes it.
# There ADZE_TEST_RUN names the run, and each listed file must execute.
set -euo pipefail

shard="${ADZE_TEST_SHARD:?}"
package="${CARGO_PKG_NAME:?}"
binary="${1##*/}"
target="${binary%-*}"
# Library and binary targets have no file of their own under tests/.
test_file=false
if [[ -e "tests/$target.rs" || -e "tests/$target/main.rs" ]]; then test_file=true; fi

list="$(dirname "${BASH_SOURCE[0]}")/feature-gated-tests.txt"
listed_run="$(awk -v package="$package" -v target="$target" \
  '$1 == package && $2 == target { print $3 }' "$list")"

case "$shard" in
  tests-tool) [[ "$package" == adze-tool ]] && owned=true || owned=false ;;
  tests-core) [[ "$package" != adze-tool ]] && owned=true || owned=false ;;
  tests-features)
    [[ "$test_file" == false || "$listed_run" == "${ADZE_TEST_RUN:?}" ]] && owned=true || owned=false
    ;;
  *) printf 'Unknown test shard: %s\n' "$shard" >&2; exit 2 ;;
esac

if [[ "$owned" == false ]]; then
  printf 'Not in shard %s: %s %s\n' "$shard" "$package" "$binary"
  exit 0
fi

# Tests start their own Cargo builds, which must run every test binary.
unset ADZE_TEST_SHARD ADZE_TEST_RUN
for name in $(compgen -e | grep -E '^CARGO_TARGET_.*_RUNNER$' || true); do
  unset "$name"
done
if [[ "$test_file" == false || ( -n "$listed_run" && "$shard" != tests-features ) ]]; then
  exec "$@"
fi

output="$(mktemp)"
trap 'rm -f "$output"' EXIT
"$@" | tee "$output"
if ! grep -Eq '^test result: ok\. [1-9][0-9]* passed;' "$output"; then
  printf '%s: tests/%s executed no tests. If it needs a feature, add it to scripts/lib/feature-gated-tests.txt.\n' \
    "$package" "$target" >&2
  exit 1
fi
