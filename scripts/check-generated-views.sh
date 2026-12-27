#!/usr/bin/env bash
# Each generated target needs its own executed, named libtest evidence.
# Separate Cargo invocations keep the deterministic build free of GLR.
set -euo pipefail
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"
export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-0}"

python3 scripts/test_generated_views.py

generated_target() {
    local suite="$1" features="$2" target="$3"
    python3 scripts/run-required-test.py --required-suite "$suite" \
      --label "$target ($features)" -- \
      cargo test --locked -p adze --no-default-features --features "$features" \
        --test "$target" -- --format pretty --color never
}

generated_target generated-lr pure-rust,runtime-e2e generated_engine_execution
glr_features=pure-rust,glr,runtime-e2e,serialization
generated_target generated-glr "$glr_features" generated_engine_execution
generated_target streaming-depth "$glr_features" generated_streaming_depth
generated_target streaming-failures "$glr_features" native_failure_facts_1030
