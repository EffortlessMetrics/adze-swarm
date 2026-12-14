#!/usr/bin/env bash
set -euo pipefail

source "$(dirname "${BASH_SOURCE[0]}")/lib/required-test-output.sh"
DRY_RUN=false
if [[ "${1:-}" == "--dry-run" ]]; then
  DRY_RUN=true
fi

if [[ "$DRY_RUN" != true ]]; then
  canary_stderr="$(mktemp "${TMPDIR:-/tmp}/adze-stable-stderr.XXXXXX")"
  trap 'rm -f -- "$canary_stderr"' EXIT
fi

# Stable product canaries map to README Stable claims, plus the CLI claim
# canaries that exercise the same generated-parser path through the shipped
# binary (starter projects, quickstarts, and the #874 checkout-built
# first-hour journey, which stays Stabilizing while it proves the source-built
# user flow). Broader stabilizing/advisory surfaces remain in
# scripts/ci-product.sh.
CANARIES=(
  "README stable proof alignment|cargo test -p adze-cli readme_stable_claims_are_in_stable_product_lane -- --exact --nocapture"
  "Product Proof stable surface routing|cargo test -p adze-cli product_proof_workflow_routes_stable_claim_surfaces -- --exact --nocapture"
  "published CLI install claim boundary|cargo test -p adze-cli cargo_install_adze_cli_claims_stay_release_surface_bounded -- --exact --nocapture"
  "co-release dependency claim boundary|cargo test -p adze-cli co_release_dependency_snippets_stay_release_surface_bounded -- --exact --nocapture"
  "typed extraction exact value|cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_left_associative_addition -- --exact --nocapture"
  "typed extraction repeated-parse determinism|cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_repeated_parse_is_deterministic -- --exact --nocapture"
  "deterministic generated lexer contract|cargo test -p adze --features pure-rust --test generated_lexer_contract -- --nocapture"
  "README numeric conversion boundaries|cargo test -p xtask --test readme_numeric_conversion -- --exact readme_numeric_conversion_is_fallible --nocapture"
  "README quickstart clean-room parse and diagnostics|cargo test -p adze-cli readme_arithmetic_quickstart_builds_and_runs -- --exact --nocapture"
  "Getting Started quickstart clean-room parse and diagnostics|cargo test -p adze-cli getting_started_quickstart_builds_parses_and_reports_diagnostics -- --exact --nocapture"
  "Book quickstart clean-room parse and diagnostics|cargo test -p adze-cli book_quickstart_builds_parses_and_reports_diagnostics -- --exact --nocapture"
  # #874 Gate A3/B7 checkout-built journey: its own ~470 s budget inside this
  # job, so it runs last and the job timeout in .github/workflows/product-proof.yml
  # carries the extra headroom. One exact test ID keeps selection non-vacuous.
  "checkout-built first-hour journey|cargo test -p adze-cli --test first_hour_journey checkout_first_hour_journey_init_build_test_parse_query_diagnostics -- --exact --nocapture"
  "checked-in downstream quickstart sample|cargo test -p downstream-demo -- --nocapture"
  "checked-in downstream quickstart binary run|cargo run -p downstream-demo --quiet"
  "operator precedence core shape|cargo test -p adze-glr-core --test ambiguity_detection_comprehensive test_precedence_resolves_add_mul -- --exact --nocapture"
  "core parse-table serialization doctests|cargo test -p adze-glr-core --features serialization --doc"
  "core parse-table serialization roundtrip|cargo test -p adze-glr-core --features serialization --test serialization_v9 sv9_complex_precedence_roundtrip -- --exact --nocapture"
  "downstream acceptance tests|cargo test -p downstream-demo --lib acceptance -- --nocapture"
  "downstream edge case tests|cargo test -p downstream-demo --lib edge_case -- --nocapture"
  "downstream document projection tests|cargo test -p downstream-demo --lib document_projection -- --nocapture"
)

printf '== ci-product stable canaries ==\n'
printf 'Mode: %s\n\n' "$([[ "$DRY_RUN" == true ]] && echo dry-run || echo execute)"

for entry in "${CANARIES[@]}"; do
  IFS='|' read -r label cmd <<<"$entry"
  printf '\n[stable] %s\n' "$label"
  printf '  $ %s\n' "$cmd"

  if [[ "$DRY_RUN" == true ]]; then
    continue
  fi

  # Preserve the process exit status and keep stdout separate: stderr
  # alone cannot satisfy the downstream binary's stdout contract.
  set +e
  canary_output="$(eval "$cmd" 2>"$canary_stderr")"
  canary_status=$?
  set -e
  printf '%s\n' "$canary_output"
  cat "$canary_stderr" >&2
  if [[ $canary_status -ne 0 ]]; then
    printf '  -> FAIL (exit %s)\n' "$canary_status"
    exit 1
  fi
  if [[ "$cmd" == "cargo run "* ]]; then
    if [[ -z "${canary_output//[[:space:]]/}" ]]; then
      printf '  -> FAIL (empty stdout)\n'
      exit 1
    fi
  else
    required_test_output "$canary_output" "$label"
  fi
  printf '  -> PASS\n'
done

if [[ "$DRY_RUN" == true ]]; then
  printf '\nDry run complete.\n'
else
  printf '\nci-product-stable completed successfully.\n'
fi
