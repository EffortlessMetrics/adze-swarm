#!/usr/bin/env bash
set -euo pipefail

# Colors (fallback to no color if not TTY)
if [ -t 1 ]; then
  RED=$'\e[31m'
  GRN=$'\e[32m'
  YLW=$'\e[33m'
  BLD=$'\e[1m'
  RST=$'\e[0m'
else
  RED=""
  GRN=""
  YLW=""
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
  local label="$1"; shift
  local -a args=("$@")
  echo "${YLW}${BLD}→ Ensuring tests exist:${RST} ${label}"
  # Discover tests
  set +e
  local out
  out=$(cargo test "${args[@]}" -- --list 2>&1)
  local rc=$?
  set -e
  if [ $rc -ne 0 ]; then
    echo "${RED}✗ Failed to list tests:${RST} cargo test ${args[*]} -- --list"
    echo "$out"
    exit 1
  fi
  # Count looks like lines with a path-like test name (`foo::bar`), a legacy
  # `test foo` line, or a libtest list entry (`snapshot_foo: test`). The last
  # form has no `::`, so integration targets with only top-level tests would
  # otherwise be reported as empty (and wrongly fail this guard).
  local count
  count=$(printf "%s\n" "$out" | grep -E '(^[A-Za-z0-9_].*::|^test\s|^[A-Za-z0-9_].*: test[[:space:]]*$)' | wc -l | tr -d ' ')
  if [ "$count" -eq 0 ]; then
    echo "$out" | sed -e 's/^/  | /'
    echo "${RED}✗ No tests discovered for:${RST} cargo test ${args[*]}"
    exit 1
  fi
  echo "${GRN}✓ Found ${count} tests${RST} in ${label}"
  # Now actually run them
  cargo test "${args[@]}"
  echo "${GRN}✓ Tests passed:${RST} ${label}"
}

# Helper that tries multiple query styles and passes if any returns ≥1 test
ensure_any_tests() {
  # Args come in tuples: "<label>" <cargo args...> -- "<label>" <cargo args...> ...
  # Passes if at least one set has >=1 test discovered. Runs all non-empty sets.
  local had_any=0
  local ok_sets=()

  while [ "$#" -gt 0 ]; do
    local label="$1"; shift
    # collect args until next "--" or end
    local set_args=()
    while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do
      set_args+=("$1"); shift
    done
    [ "$#" -gt 0 ] && shift  # consume the "--" separator if present

    echo "${YLW}${BLD}→ Checking:${RST} ${label}"
    set +e
    local out
    out=$(cargo test "${set_args[@]}" -- --list 2>&1)
    local rc=$?
    set -e
    if [ $rc -ne 0 ]; then
      echo "${RED}✗ Failed to list tests for:${RST} cargo test ${set_args[*]} -- --list"
      echo "$out"
      exit 1
    fi
    local count
    count=$(printf "%s\n" "$out" | grep -E '(^[A-Za-z0-9_].*::|^test\s|^[A-Za-z0-9_].*: test[[:space:]]*$)' | wc -l | tr -d ' ')
    if [ "$count" -gt 0 ]; then
      had_any=1
      ok_sets+=("${label}::$(printf "%q " "${set_args[@]}")")
      echo "${GRN}✓ Found ${count} tests${RST} in ${label}"
    else
      echo "${YLW}• No tests discovered in ${label}${RST}"
    fi
  done

  if [ "$had_any" -eq 0 ]; then
    echo "${RED}✗ No tests discovered in any provided set.${RST}"
    exit 1
  fi

  # Run all discovered sets
  for entry in "${ok_sets[@]}"; do
    local label="${entry%%::*}"
    # shellcheck disable=SC2206
    local args=( ${entry#*::} )
    echo "${YLW}${BLD}→ Running:${RST} ${label}"
    cargo test "${args[@]}"
    echo "${GRN}✓ Passed:${RST} ${label}"
  done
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

# Runtime (lib + integration): pass if either exists, run both if present
ensure_any_tests \
  "runtime (lib)" -p adze --lib -- \
  "runtime (integration)" -p adze --tests

# Runtime (extended grammar/GLR profile): `with-grammars` is not a default
# feature, so the default-feature entries above select 0 of these tests and the
# snapshot family stays invisible when it rots (#1479). `ensure_tests` also
# fails if the profile ever stops selecting tests.
ensure_tests "runtime (extended grammar snapshots)" \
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
  ensure_tests "ts-bridge" -p ts-bridge --features ts-ffi-raw
fi

# Optional: runtime E2E pack (opt-in only)
if [ "${RUNTIME_E2E:-0}" = "1" ]; then
  ensure_tests "runtime (e2e)" -p adze --features runtime-e2e
fi

echo "${GRN}${BLD}All checks passed.${RST}"