#!/usr/bin/env bash
# Exercise the actual tree-sitter-json grammar and its extracted tables.
set -euo pipefail
cd "$(dirname "$0")/.."

python3 scripts/run-required-test.py --label "Tree-sitter bridge" -- \
    cargo test --locked --manifest-path tools/ts-bridge/Cargo.toml \
    --features with-grammars,ts-ffi-raw

# Require execution in every target. A missing feature can leave an entire
# integration binary empty even when the other tests run successfully.
for target in test_json_debug test_json_empty_object test_json_parity test_streaming_lexer; do
    python3 scripts/run-required-test.py --label "$target" -- \
        cargo test --locked -p adze-glr-core --features json-parity --test "$target"
done
