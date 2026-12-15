#!/usr/bin/env bash
# Local advisory checks for docs/reference/parser-cookbook.md.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# Cargo keeps the workspaces separate by default. Preserve that separation
# under explicit overrides too: both builds can write deps/libadze.rlib.
run_suite() (
    local workspace=$1 label=$2 count=$3
    shift 3
    if [[ -n "${CARGO_TARGET_DIR:-}" ]]; then
        export CARGO_TARGET_DIR="$CARGO_TARGET_DIR/adze-cookbook/$workspace"
    fi
    if [[ -n "${CARGO_BUILD_BUILD_DIR:-}" ]]; then
        export CARGO_BUILD_BUILD_DIR="$CARGO_BUILD_BUILD_DIR/adze-cookbook/$workspace"
    fi

    python3 scripts/run-required-test.py --label "$label" --expected-tests "$count" -- \
        cargo test --locked "$@"
)

recipes=(--manifest-path examples/cookbook/Cargo.toml)
run_suite standalone "cookbook library" 19 "${recipes[@]}" --lib
run_suite standalone "cookbook library with JSON" 20 "${recipes[@]}" --lib --features serialization
run_suite standalone "settings example" 2 "${recipes[@]}" --example config
run_suite standalone "document query example" 2 "${recipes[@]}" --features query --example query

run_suite runtime "runtime cookbook" 6 -p adze --features pure-rust,glr,ts-compat --test cookbook
run_suite runtime "runtime cookbook with JSON" 7 -p adze --features pure-rust,glr,ts-compat,serialization --test cookbook
