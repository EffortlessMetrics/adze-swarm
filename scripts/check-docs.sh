#!/usr/bin/env bash
# A read-only check for contributors and the documentation part of C5.
set -euo pipefail
CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"

# Cargo gives the encoded variable precedence over RUSTDOCFLAGS.
unset CARGO_ENCODED_RUSTDOCFLAGS
export RUSTDOCFLAGS="-D warnings"
cargo doc --locked --workspace --no-deps --features strict_docs
cargo doc --locked --workspace --no-deps --all-features

# Require the documented examples by item so they can move between lines.
# Compare the full list of discovered test names to the actual results.
row() {
    python3 scripts/check-matrix-row.py --no-ignored "$@"
}
row --require compress::TableCompressor::compress \
    --require helpers::collect_token_indices --require helpers::eof_accepts_or_reduces \
    "Table generation examples" --locked -p adze-tablegen --doc --features strict_docs
row --require glr_trace --require conflict_inspection --require conflict_inspection::count_conflicts \
    "GLR examples" --locked -p adze-glr-core --doc --features strict_docs
row --require readme_arithmetic_quickstart_builds_and_runs \
    --require macro_reference_grammars_build_and_parse \
    --require getting_started_quickstart_builds_parses_and_reports_diagnostics \
    --require book_quickstart_builds_parses_and_reports_diagnostics \
    --require quick_start_md_builds_runs_and_reports_errors \
    --require dynamic_loading_docs_quote_the_refusal_and_never_describe_a_loader \
    "README, tutorial and book" --locked -p adze-cli --test readme_quickstart
