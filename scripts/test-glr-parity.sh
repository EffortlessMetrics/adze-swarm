#!/usr/bin/env bash
# Exercise the actual tree-sitter-json grammar and its extracted tables.
set -euo pipefail
cd "$(dirname "$0")/.."

python3 scripts/run-required-test.py --label "Tree-sitter bridge" -- \
    cargo test --locked --manifest-path tools/ts-bridge/Cargo.toml \
    --features with-grammars,ts-ffi-raw

# Verify the complete suites. In particular, the lexer-only test must
# never stand in for the streaming parse of the extracted grammar.
run_json_suite() {
    local target="$1" expected="$2"
    python3 scripts/run-required-test.py --label "$target" --expected-tests "$expected" -- \
        cargo test --locked -p adze-glr-core --features json-parity --test "$target"
}

run_json_suite test_json_debug 1
run_json_suite test_json_empty_object 1
run_json_suite test_json_parity 1
run_json_suite test_streaming_lexer 2
