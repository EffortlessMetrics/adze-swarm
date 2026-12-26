#!/usr/bin/env bash
# These targets can select no tests in the default workspace build.
set -euo pipefail
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"
export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-0}"
features=pure-rust,glr,runtime-e2e,serialization,ts-compat,query,with-grammars

# The standalone consumer resolves ts-compat against its own lockfile.
# Check the same graph as the package-wide fetch, limited to this host.
echo "Checking locked example dependencies for selected-tree compatibility"
cargo fetch --locked --manifest-path example/Cargo.toml --target host-tuple

selected_tree_target() {
    local suite="$1" target="$2"
    python3 scripts/run-required-test.py --required-suite "$suite" \
      --label "$target ($features)" -- \
      cargo test --locked -p adze --no-default-features --features "$features" \
        --test "$target" -- --format pretty --color never
}

selected_tree_target document-projections projection_equivalence
selected_tree_target generated-compat ts_compat_upstream_differential
selected_tree_target field-consumers gate_b_node_types_consumers
selected_tree_target document-storage document_storage_receipts
