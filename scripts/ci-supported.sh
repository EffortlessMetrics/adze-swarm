#!/usr/bin/env bash
set -euo pipefail

# Run everything unless SUPPORTED_PROOF_PART names one part. The merge queue runs the three parts in
# parallel jobs: `checks` holds everything except the main test command,
# which `tests-tool` and `tests-core` share by package.
part="${SUPPORTED_PROOF_PART:-all}"
unset SUPPORTED_PROOF_PART # tests that run this script choose their own part
case "$part" in
  all | checks | tests-tool | tests-core) ;;
  *) printf 'Unknown SUPPORTED_PROOF_PART: %s\n' "$part" >&2; exit 2 ;;
esac

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"
export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-0}"

supported_crate_paths=(
  runtime
  macro
  tool
  common
  ir
  glr-core
  tablegen
)

supported_crates=(
  -p adze
  -p adze-macro
  -p adze-tool
  -p adze-common
  -p adze-ir
  -p adze-glr-core
  -p adze-tablegen
)

test_args=(--test-threads="$RUST_TEST_THREADS" --quiet)

# Keep executed-test accounting shared with the individual product canaries.
source "$(dirname "${BASH_SOURCE[0]}")/lib/required-test-output.sh"

run_checks() {
  ./scripts/fmt-workspace.sh --check "${supported_crate_paths[@]}"

  cargo clippy "${supported_crates[@]}" --all-targets -- -D warnings

  # #1267: exercise the validator itself once in this existing integration job.
  # Passing these regressions does not prove the ledger commands were executed.
  python3 scripts/test_support_tier_qualification.py
  cargo clippy --locked -p xtask --lib --test support_tier_proof_commands -- -D warnings
  # Derive the exact count from the selected target's own enumeration, not a
  # pinned global total: a merge group that adds tests to this target (from
  # another PR) grows the enumeration and the expectation together, while an
  # ignored/filtered/missing test in the selected suite is still refused.
  validator_test_list="$(cargo test --locked -p xtask --test support_tier_proof_commands -- --list)"
  validator_expected_tests="$(printf '%s\n' "$validator_test_list" | awk '/: test$/ { count++ } END { print count + 0 }')"
  if [[ "$validator_expected_tests" -eq 0 ]]; then
    printf 'support-tier validator regressions enumerated no tests; refusing vacuous pass.\n' >&2
    exit 1
  fi
  python3 scripts/run-required-test.py --label "support-tier validator regressions (static screen only)" --expected-tests "$validator_expected_tests" -- \
    cargo test --locked -p xtask --test support_tier_proof_commands -- --nocapture
}

run_tests() {
  set +e
  supported_output="$(cargo test "${supported_crates[@]}" --lib --tests --bins -- "${test_args[@]}" 2>&1)"
  supported_status=$?
  set -e
  printf '%s\n' "$supported_output"
  if [[ $supported_status -ne 0 ]]; then
    exit "$supported_status"
  fi
  required_test_output "$supported_output" "supported lib/tests/bins"
}

run_doctests() {
  set +e
  doctest_output="$(cargo test -p adze-glr-core --features serialization --doc -- "${test_args[@]}" 2>&1)"
  doctest_status=$?
  set -e
  printf '%s\n' "$doctest_output"
  if [[ $doctest_status -ne 0 ]]; then
    exit "$doctest_status"
  fi
  required_test_output "$doctest_output" "supported doctests"
}

if [[ "$part" == all || "$part" == checks ]]; then
  run_checks
fi
if [[ "$part" == tests-* ]]; then
  host="$(rustc -vV | sed -n 's/^host: //p')"
  runner="CARGO_TARGET_$(tr 'a-z-' 'A-Z_' <<<"$host")_RUNNER"
  export ADZE_TEST_SHARD="$part"
  export "$runner=$PWD/scripts/lib/run-test-shard.sh"
fi
if [[ "$part" != checks ]]; then
  run_tests
fi
if [[ "$part" == all || "$part" == checks ]]; then
  run_doctests
fi
