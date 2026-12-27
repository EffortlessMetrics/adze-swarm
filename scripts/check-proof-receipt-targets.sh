#!/usr/bin/env bash
set -euo pipefail

base=$(jq -er '.merge_group.base_sha' "$GITHUB_EVENT_PATH")
head=$(jq -er '.merge_group.head_sha' "$GITHUB_EVENT_PATH")
[[ $base =~ ^[0-9a-f]{40}$ && $head =~ ^[0-9a-f]{40}$ && $(git rev-parse HEAD) == "$head" ]] ||
  { echo 'Invalid merge-group range or checkout.' >&2; exit 1; }
# A shallow checkout may lack the event base. Only a proven, nonempty
# ancestry range can establish that the relevant paths were unchanged.
# Include every Cargo manifest so new or renamed path dependencies are covered.
if [[ $base == "$head" ]] || ! git merge-base --is-ancestor "$base" "$head"; then
  echo 'Distinct base ancestry unverified; running both focused suites.' >&2
elif git diff --quiet --no-renames "$base" "$head" -- \
  ':(glob)**/Cargo.toml' Cargo.lock .cargo rust-toolchain.toml justfile \
  .github/workflows/em-ci-routed-rust.yml \
  xtask/src/{cargo_flags,executed_proof,proof,lib,main}.rs \
  xtask/src/proof/package_wide.rs \
  xtask/tests/{executed_proof,proof_receipts}.rs \
  xtask/tests/support/{package_wide_ledger_rows,package_wide_receipts}.rs \
  scripts/{ci-supported.sh,check-proof-receipt-targets.sh,run-required-test.py} \
  scripts/lib/{required-test-output,run-test-shard}.sh; then
  echo 'Proof receipt inputs unchanged; skipping focused suites.'
  exit 0
else
  status=$?
  [[ $status == 1 ]] || exit "$status"
fi

for target in executed_proof proof_receipts; do
  suite=(cargo test --locked -p xtask --test "$target")
  count=$("${suite[@]}" -- --list | awk '/: test$/ { n++ } END { print n+0 }')
  python3 scripts/run-required-test.py --label "xtask $target" --expected-tests "$count" -- \
    "${suite[@]}" -- --format pretty
done
