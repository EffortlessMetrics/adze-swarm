#!/usr/bin/env bash
set -euo pipefail

# Colors (fallback to no color if not TTY)
if [ -t 1 ]; then
  GRN=$'\e[32m'
  BLD=$'\e[1m'
  RST=$'\e[0m'
else
  GRN=""
  BLD=""
  RST=""
fi

# Use a dedicated build dir to avoid lock contention with other cargo jobs
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/precommit}"

# (opt-in) Make rustc warnings fatal too: RUSTC_WARN_FATAL=1 .githooks/pre-commit
if [[ -n "${RUSTC_WARN_FATAL:-}" ]]; then
  case " ${RUSTFLAGS:-} " in
    *" -D warnings "*) ;;                                  # already present
    *) export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" ;;
  esac
  echo "${BLD}Rustc warnings → errors (RUSTC_WARN_FATAL=1).${RST}"
fi

ensure_tests() {
  python3 "$(dirname "$0")/check-matrix-row.py" "$@"
}

echo "${BLD}Formatting & linting…${RST}"
cargo fmt --all -- --check
# Only lint core crates with strict warnings - other crates may have more relaxed requirements
cargo clippy -p adze -p adze-glr-core -p adze-ir -p adze-tablegen --lib -- -D warnings

# (opt-in) Lint test code too: CLIPPY_TESTS=1 .githooks/pre-commit
if [[ -n "${CLIPPY_TESTS:-}" ]]; then
  echo "${BLD}Clippy (tests)…${RST}"
  cargo clippy -p adze -p adze-glr-core -p adze-ir -p adze-tablegen --tests -- -D warnings
fi

# (opt-in) Enforce strict docs across the workspace: STRICT_DOCS=1 .githooks/pre-commit
if [[ -n "${STRICT_DOCS:-}" ]]; then
  echo "${BLD}Strict docs (workspace)…${RST}"
  cargo clippy --workspace --all-targets -D warnings --features strict_docs
fi

echo "${BLD}Running test matrix…${RST}"

# Core (dev features)
ensure_tests "glr-core (dev)" -p adze-glr-core

# Core (strict invariants) — some manual-table tests should be gated off here
ensure_tests "glr-core (strict)" -p adze-glr-core --features strict-invariants

# Cargo --tests also includes library tests. Preserve both selectors and
# require each command to execute its own discovered selection.
ensure_tests "runtime (lib)" -p adze --lib
ensure_tests "runtime (tests)" -p adze --tests

# Default features omit these snapshots. Check the GLR alternatives test by
# name so another passing snapshot cannot hide its removal or an ignore.
ensure_tests --require snapshot_glr_forest_ambiguous_alternatives \
  "runtime (extended grammar snapshots)" \
  -p adze --features "pure-rust,query,with-grammars,serialization,ts-compat" \
  --test parse_tree_snapshots

# Tablegen tests
ensure_tests "tablegen" -p adze-tablegen

# IR tests
ensure_tests "ir" -p adze-ir

# Tool tests
ensure_tests "tool" -p adze-tool

# Macro tests
ensure_tests "macro" -p adze-macro

# Optional: ts-bridge tests when feature is enabled
if [ "${TS_BRIDGE_TESTS:-0}" = "1" ]; then
  # The standalone lockfile and the runtime dev-dependency can both emit
  # libts_bridge.rlib with different serde builds. Keep those outputs apart.
  CARGO_TARGET_DIR="$CARGO_TARGET_DIR/ts-bridge" \
    ensure_tests "ts-bridge" --manifest-path tools/ts-bridge/Cargo.toml --features ts-ffi-raw
fi

# Optional: runtime E2E pack (opt-in only)
if [ "${RUNTIME_E2E:-0}" = "1" ]; then
  ensure_tests "runtime (e2e)" -p adze --features runtime-e2e
fi

echo "${GRN}${BLD}All checks passed.${RST}"
