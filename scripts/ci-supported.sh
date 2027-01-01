#!/usr/bin/env bash
set -euo pipefail

# SUPPORTED_PROOF_PART names one part. Without it, this runs all but
# `tests-features`, which `just ci-supported` then starts by itself. The merge
# queue runs the four parts in parallel jobs: `tests-tool` and `tests-core`
# share the main test command by package, `tests-features` runs tests which that
# command leaves out, mostly because they need other features, and `checks`
# holds everything else.
part="${SUPPORTED_PROOF_PART:-all}"
unset SUPPORTED_PROOF_PART # tests that run this script choose their own part
case "$part" in
  all | checks | tests-tool | tests-core | tests-features) ;;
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
  engine
)

supported_crates=(
  -p adze
  -p adze-macro
  -p adze-tool
  -p adze-common
  -p adze-ir
  -p adze-glr-core
  -p adze-tablegen
  -p adze-engine
)

test_args=(--test-threads="$RUST_TEST_THREADS" --quiet)

# Keep executed-test accounting shared with the individual product canaries.
source "$(dirname "${BASH_SOURCE[0]}")/lib/required-test-output.sh"

# Cargo starts each test binary through run-test-shard.sh. The setting is an
# argument, so builds that the tests start themselves don't inherit it. Native
# Windows Cargo can't start a script, hence the explicit Bash.
runner_args=()
use_test_runner() {
  local host bash_path="$BASH" runner="$PWD/scripts/lib/run-test-shard.sh"
  if command -v cygpath >/dev/null; then
    bash_path="$(cygpath -m "$bash_path")"
    runner="$(cygpath -m "$runner")"
  fi
  host="$(rustc -vV | sed -n 's/^host: //p')"
  runner_args=(--config "target.$host.runner=['$bash_path', '$runner']")
  export ADZE_TEST_SHARD="$part"
}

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
  supported_output="$(cargo test "${runner_args[@]}" "${supported_crates[@]}" --lib --tests --bins -- "${test_args[@]}" 2>&1)"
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

# Run one group from feature-gated-tests.txt. The arguments select the features,
# packages and any further targets.
run_listed_tests() {
  local run="$1" name status output
  shift
  local targets=()
  while read -r name; do
    targets+=(--test "$name")
  done < <(awk -v run="$run" '!/^#/ && $3 == run { print $2 }' scripts/lib/feature-gated-tests.txt | sort -u)
  if [[ ${#targets[@]} -eq 0 ]]; then
    printf 'No test files are listed for %s.\n' "$run" >&2
    exit 1
  fi
  set +e
  output="$(ADZE_TEST_RUN="$run" cargo test --locked "${runner_args[@]}" "$@" "${targets[@]}" -- "${test_args[@]}" 2>&1)"
  status=$?
  set -e
  printf '%s\n' "$output"
  if [[ $status -ne 0 ]]; then
    exit "$status"
  fi
  required_test_output "$output" "tests with $run"
}

run_macro_reference_test() {
  # The grammars in the macro reference. Only the nightly built them before.
  local output status
  set +e
  output="$(cargo test --locked -p adze-cli --test readme_quickstart macro_reference_grammars_build_and_parse -- "${test_args[@]}" 2>&1)"
  status=$?
  set -e
  printf '%s\n' "$output"
  if [[ $status -ne 0 ]]; then
    exit "$status"
  fi
  required_test_output "$output" "macro reference grammars"
}

run_feature_tests() {
  # Examples ship with the packages, and some of them hold tests.
  run_listed_tests all-features --all-features "${supported_crates[@]}" --lib --examples
  run_listed_tests without-strict-invariants -p adze-glr-core --features test-api
  run_listed_tests pure-rust-parsers -p adze-tool --no-default-features --features pure_rust_parsers
}

# The generated grammar matrix claims these fixtures with and without `glr`.
run_example_tests() {
  local output status features
  for features in pure-rust adze/glr; do
    local skipped=()
    if [[ "$features" == adze/glr ]]; then
      # The documented choice between readings with `glr` when a grammar
      # declares no level (`let ... in f y`).
      skipped=(
        --skip lambda_calculus::tests::lambda_let_binding
        --skip lambda_calculus::let_binding
      )
    fi
    # adze also builds as a cdylib, whose file name is the same for all
    # features. Cargo would otherwise link the copy from another run.
    cargo clean --quiet --locked --manifest-path example/Cargo.toml --target-dir example/target -p adze
    set +e
    output="$(cargo test --locked --manifest-path example/Cargo.toml --target-dir example/target --features "$features" -- "${test_args[@]}" "${skipped[@]}" 2>&1)"
    status=$?
    set -e
    printf '%s\n' "$output"
    if [[ $status -ne 0 ]]; then
      exit "$status"
    fi
    required_test_output "$output" "example tests ($features)"
  done
}

# Another version of the Tree-sitter C library than the workspace links, hence
# a package of its own.
run_engine_parity() {
  local output status
  set +e
  output="$(cargo test --locked --manifest-path engine/parity/Cargo.toml --target-dir engine/parity/target --test same_results --test stops -- "${test_args[@]}" 2>&1)"
  status=$?
  set -e
  printf '%s\n' "$output"
  if [[ $status -ne 0 ]]; then
    exit "$status"
  fi
  required_test_output "$output" "comparison of adze-engine with Tree-sitter"
}

if [[ "$part" == all || "$part" == checks ]]; then
  run_checks
  run_engine_parity
fi
if [[ "$part" == tests-features ]]; then
  run_example_tests
  run_macro_reference_test
fi
if [[ "$part" == all || "$part" == tests-tool || "$part" == tests-core ]]; then
  use_test_runner
  run_tests
fi
if [[ "$part" == tests-features ]]; then
  use_test_runner
  run_feature_tests
fi
if [[ "$part" == all || "$part" == checks ]]; then
  run_doctests
fi
