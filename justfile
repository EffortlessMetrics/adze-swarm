#!/usr/bin/env just --justfile
# Adze development shortcuts
#
# If you see: error: I/O error in runtime dir ... Permission denied
# Run . ./scripts/just-ensure-tmpdir.sh in this shell and retry.
# Or set JUST_TEMPDIR to a writable directory.

set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
# Git for Windows installs Bash here, but does not always put it on PATH for
# PowerShell-launched tools. Keep just recipes usable from a clean Windows shell.
set windows-shell := ["C:\\Program Files\\Git\\bin\\bash.exe", "-eu", "-o", "pipefail", "-c"]

# Check Rust formatting in workspace members, including standalone test fixtures
fmt:
    @./scripts/fmt-workspace.sh --check || { code=$?; echo 'For formatting differences, run `just fmt-fix` and review `git diff`.' >&2; exit "$code"; }

# Apply rustfmt to the same files checked by `just fmt`
fmt-fix:
    ./scripts/fmt-workspace.sh --emit=files

# Run clippy on core workspace members
clippy:
    cargo clippy -p adze -p adze-glr-core -p adze-ir -p adze-tablegen --lib -- -D warnings

# Run tests on core workspace members
test:
    cargo test -p adze -p adze-glr-core -p adze-ir -p adze-tablegen --lib

# Test the standalone and runtime cookbook recipes (advisory)
cookbook:
    @bash scripts/check-cookbook.sh

# Fast check for iteration (uses dev-fast profile)
check-fast:
    cargo check -p adze -p adze-ir -p adze-glr-core --profile dev-fast

# Check book navigation and included source snippets offline
check-book:
    python3 -B scripts/check_book.py

# Classify the facade, compare the six API snapshots and compile the runtime without backend features
check-api:
    cargo run --locked -q -p xtask -- api-snapshot --all-profiles --check
    cargo check --locked -p adze --lib --no-default-features

# Compare the release API inventory (Linux x86_64 only, because the file records that host)
check-api-inventory:
    cargo run --locked -q -p xtask -- api-inventory --check

# Check contributor tools, book navigation, lint results and package preview
check-dev-tools: check-book
    python3 -B scripts/test_check_book.py -v
    python3 scripts/test_review_guidance.py -v
    python3 -B scripts/test_cleanup_worktrees.py -v
    python3 -B scripts/test_golden_references.py -v
    python3 scripts/run-required-test.py --label "xtask package preview" --expected-tests 1 -- cargo test --locked -p xtask --test cli_entrypoint_1098
    python3 scripts/run-required-test.py --label "xtask lint process results" --expected-tests 3 -- cargo test --locked -p xtask --test lint_command
    python3 scripts/run-required-test.py --label "xtask policy report" --expected-tests 6 -- cargo test --locked -p xtask --test policy_report
    python3 -B scripts/test_disabled_tests.py -v
    python3 scripts/run-required-test.py --label "xtask API snapshot controls" --expected-tests 18 -- cargo test --locked -p xtask --test api_snapshot

# Run pre-commit checks
pre:
    .githooks/pre-commit

# Run pre-commit with test clippy enabled
pre-tests:
    CLIPPY_TESTS=1 .githooks/pre-commit

# Check book sources, build Rustdoc and run examples without staging changes
pre-docs: check-book
    bash scripts/check-docs.sh

# Run pre-commit with warnings as errors
pre-warn:
    RUSTC_WARN_FATAL=1 .githooks/pre-commit

# Build everything
build:
    cargo build --workspace --exclude adze-cli
    cargo build -p adze-cli

# Build with release optimizations
release:
    cargo build --release --all

# Run test matrix script
matrix:
    ./scripts/test-matrix.sh

# Check ts-bridge linking
smoke:
    ./scripts/smoke-link.sh ts-bridge

# Run tests with perf counters enabled
bench-perf:
    cargo test --features perf-counters

# Update insta snapshots
snap:
    cargo insta review

# Update docs/status/KNOWN_RED.md whenever ci-supported targets change.
# Run formatting, strict Clippy and tests for the eight supported core crates
# (the merge queue sets SUPPORTED_PROOF_PART to run one part: checks, tests-tool, tests-core or tests-features)
ci-supported:
    # #867: authoritative no-panic gate. Cheap static scan first so the
    # supported proof and the required merge context fail on new unreceipted
    # production panic-family debt without spending the full proof budget.
    cargo run -q -p xtask -- check-no-panic-family --mode blocking-ceiling
    ./scripts/ci-supported.sh
    if [[ "${SUPPORTED_PROOF_PART:-all}" == all ]]; then SUPPORTED_PROOF_PART=tests-features ./scripts/ci-supported.sh; fi
    if [[ "${SUPPORTED_PROOF_PART:-all}" != tests-* ]]; then just _ci-supported-tooling; fi

_ci-supported-tooling:
    # A broken link otherwise reaches main and fails only the nightly.
    env -u CARGO_ENCODED_RUSTDOCFLAGS RUSTDOCFLAGS="-D warnings" cargo doc --locked --all-features --no-deps -p adze -p adze-macro -p adze-tool -p adze-common -p adze-ir -p adze-glr-core -p adze-tablegen -p adze-engine
    cargo test --locked -p xtask --test guide_samples
    RELEASE_SURFACE_MODE=fixed ./scripts/validate-release-surface.sh
    ./scripts/check-publish.sh
    # Default-feature checks can't see these three.
    cargo clippy --locked -p adze --lib --no-default-features --features tree-sitter-c2rust -- -D warnings
    cargo clippy --locked --manifest-path example/Cargo.toml -- -D warnings
    cargo clippy --locked --manifest-path engine/parity/Cargo.toml --all-targets -- -D warnings
    cargo check --locked --all-features --all-targets -p adze -p adze-macro -p adze-tool -p adze-common -p adze-ir -p adze-glr-core -p adze-tablegen -p adze-engine
    bash scripts/check-generated-views.sh
    bash scripts/check-selected-trees.sh
    just check-dev-tools
    @if [[ "${GITHUB_EVENT_NAME:-}" == merge_group ]]; then bash scripts/check-proof-receipt-targets.sh; fi

# List the stable product checks without building or running them
ci-product-plan:
    ./scripts/ci-product-stable.sh --dry-run

# Test README Stable claims and the checkout-built CLI journey
ci-product-stable:
    ./scripts/ci-product-stable.sh

# Run the broader advisory checks across support tiers
ci-product-advisory:
    ./scripts/ci-product.sh

# Run mutation testing on adze-ir (quick check)
mutate crate="adze-ir":
    cargo mutants -p {{crate}} --timeout-multiplier 2 -- --lib

# Run mutation testing on all supported crates
mutate-all:
    cargo mutants -- --lib

# Verify MSRV is consistent across all Cargo.toml files
check-msrv:
    ./scripts/check-msrv.sh

# Show crates.io publish order
publish-order:
    ./scripts/publish-order.sh

# Verify publish metadata and cargo package file lists for the release surface
check-publishable:
    ./scripts/check-publish.sh

# Verify every workspace package declares an explicit Cargo publish key
check-publish-stance:
    ./scripts/check-publish-stance.sh

# Generate policy/release-graph.toml from ledger-published crates
generate-release-graph:
    cargo run -q -p xtask -- generate-release-graph

# Verify committed release graph matches ledger-selected dependency order
check-release-graph:
    cargo run -q -p xtask -- check-release-graph

# Print committed release-graph ordered crate names (one per line)
print-release-graph:
    cargo run -q -p xtask -- print-release-graph

# Inspect isolated local-registry package-first receipt plan (#856)
verify-local-release-install version:
    cargo run -q -p xtask -- verify-local-release-install --version {{version}} --dry-run

# Verify a crate package with local patches for unpublished co-release crates
package-local crate:
    ./scripts/package-local-release.sh {{crate}}

# Clean build artifacts
clean:
    cargo clean

# Clean disposable target subtrees without dropping the full workspace cache
clean-light:
    #!/usr/bin/env bash
    set -euo pipefail
    rm -rf \
      target/deterministic-codegen \
      target/precommit \
      target/ci \
      target/glr-parity-test \
      target/tmp \
      target/flycheck*

# Clean a single package's artifacts instead of the whole target tree
clean-package crate:
    cargo clean -p {{crate}}

# List registered Git worktrees
worktree-list:
    ./scripts/cleanup-worktrees.sh list

# Prune stale registrations for missing Git worktrees
worktree-prune-stale:
    ./scripts/cleanup-worktrees.sh prune-stale

# ----------------------------------------------------------------------------
# Policy stack — see docs/CLIPPY_POLICY.md, NO_PANIC_POLICY.md, FILE_POLICY.md.
# The no-panic check defaults to its blocking mode; the other checks remain
# advisory until their baselines are reviewed and committed.
# ----------------------------------------------------------------------------

# Run every policy check and emit target/policy/policy-report.md
policy:
    cargo run -q -p xtask -- policy-report

# Check unreceipted panic-family debt (blocking by default; #867)
policy-no-panic mode="blocking-ceiling":
    cargo run -q -p xtask -- check-no-panic-family --mode {{mode}}

# Generate target/policy/no-panic-proposed.toml for review
policy-no-panic-propose:
    cargo run -q -p xtask -- no-panic-propose

# Regenerate policy/no-panic-production-ceiling.toml and print the delta
policy-no-panic-generate-ceiling:
    cargo run -q -p xtask -- generate-no-panic-ceiling

# Check non-Rust files against policy/non-rust-allowlist.toml (advisory)
policy-files mode="advisory":
    cargo run -q -p xtask -- check-file-policy --mode {{mode}}

# Verify Cargo.toml / clippy.toml against policy/clippy-lints.toml (advisory)
policy-lints mode="advisory":
    cargo run -q -p xtask -- check-lint-policy --mode {{mode}}

# Lint workflows against policy/ci-lane-whitelist.toml (advisory)
policy-ci-lane-whitelist mode="advisory":
    cargo run -q -p xtask -- check-ci-lane-whitelist --mode {{mode}}
