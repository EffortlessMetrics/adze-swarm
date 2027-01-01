# Product Proof Map

**Status:** release-readable companion to `SUPPORT_TIERS.md`
**Source of truth:** `SUPPORT_TIERS.md`
**Last updated:** 2026-12-25 · Dangling-else evidence only (#873).

This map answers one question quickly: which product claims have proof, and
where is that proof owned?

`SUPPORT_TIERS.md` remains the authoritative support-tier ledger. This file
summarizes the current release-facing claims so users, maintainers, and agents
do not have to mine the dense tier table for the common decision points.
For the stricter objective-level completion audit, see
[`PRODUCT_OBJECTIVE_AUDIT.md`](./PRODUCT_OBJECTIVE_AUDIT.md).

## Claim Map

| Product claim | Tier | Source of truth | Representative proof | Release note |
|---|---|---|---|---|
| Typed Rust extraction works for supported generated grammars. | Stable | `SUPPORT_TIERS.md`; README capability table | `just ci-supported`; `cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_left_associative_addition -- --exact --nocapture`; `cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_repeated_parse_is_deterministic -- --exact --nocapture` | Stable 0.8+ user contract. |
| Pure-Rust generated parsers can be used from clean downstream crates. | Stable | `SUPPORT_TIERS.md`; README quickstart; getting-started tutorial | `just ci-product-stable`; `cargo test -p adze-cli readme_arithmetic_quickstart_builds_and_runs -- --exact --nocapture`; `cargo test -p downstream-demo -- --nocapture`; `cargo run -p downstream-demo --quiet` | Stable claim with in-workspace downstream path-dependency proof (`samples/downstream-demo`, `publish = false`); not a clean external-crate or crates.io proof. |
| Operator precedence works for the documented arithmetic shape. | Stable | `SUPPORT_TIERS.md`; README example | `cargo test -p adze-cli readme_arithmetic_quickstart_builds_and_runs -- --exact --nocapture`; `cargo test -p adze-glr-core --test ambiguity_detection_comprehensive test_precedence_resolves_add_mul -- --exact --nocapture` | Stable for proven expression grammar shapes, not every ambiguous grammar. |
| Core parse-table serialization roundtrips. | Stable | `SUPPORT_TIERS.md` | `cargo test -p adze-glr-core --features serialization --doc`; `cargo test -p adze-glr-core --features serialization --test serialization_v9 sv9_complex_precedence_roundtrip -- --exact --nocapture` | Stable for core table serialization. Document JSON remains experimental. |
| Runtime S-expression formatting has a parseable canonical helper. | Experimental | `SUPPORT_TIERS.md`; `adze-swarm#706` | `cargo test -p adze --features serialization --test test_serialization_roundtrip sexpr -- --nocapture`; `cargo test -p adze --features serialization --test tree_sexp_serialization_comprehensive sexp -- --nocapture`; `cargo test -p adze --features serialization --lib parse_sexpr -- --nocapture` | `SExpr::to_canonical_sexpr()` and `SExpr::write_canonical_sexpr()` are the roundtrip-oriented helper API. `Display for SExpr` remains raw/debug-style, and this is not a Stable README, CLI/WASM schema, Tree-sitter parity, or release/install claim. |
| GLR conflict routing preserves and selects proven ambiguity cases. | Stabilizing | `SUPPORT_TIERS.md`; `tests/fixtures/catalog.toml`; `ADZE-SPEC-0007`; `ADZE-ADR-0003` | `cargo test -p adze --features "pure-rust,glr,runtime-e2e" --test test_e2e_ambiguous_grammar_glr generated_ambiguous_expr_glr_runtime_retains_multiple_complete_alternatives -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,glr,runtime-e2e" --test generated_reduce_reduce_gap -- --nocapture`; `cargo test -p adze --features "pure-rust,glr,serialization,ts-compat" --test projection_equivalence glr_ambiguous_expr_parse_document_ast_and_json_agree -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,glr,serialization,ts-compat" --test projection_equivalence glr_dangling_else_parse_document_ast_and_json_agree -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,glr,serialization,ts-compat" --test projection_equivalence glr_ambiguous_expr_tree_sitter_projection_matches_document -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,glr,serialization,ts-compat" --test projection_equivalence glr_reduce_reduce_tree_sitter_projection_matches_document -- --exact --nocapture` | The [dangling-else checks](SUPPORT_TIERS.md#dangling-else-checks) extend the #964/#966 fixtures. They verify that the selected tree attaches `else` to the inner `if`. They distinguish the two alternatives, check the Tree-sitter view recursively and compare output across processes. Use all four features shown for `projection_equivalence` and one test filter per command (#998). The full serialization matrix, forest export, broader ambiguity policy and Stable promotion remain open. |
| Tablegen emits bounded `TSLanguage` ABI metadata that runtime decode can preserve for focused generated fixtures. | Stabilizing | `SUPPORT_TIERS.md`; `ADZE-SPEC-0006` | `cargo test -p adze-tablegen --all-features`; `cargo test -p adze --features "pure-rust,glr,ts-compat" --test tablegen_abi_decode_roundtrip combined_tslanguage_decode_preserves_metadata_fields_aliases_externals_and_lex_modes -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,glr,runtime-e2e,ts-compat" --test test_e2e_ambiguous_grammar_glr tablegen_abi_decode_preserves_generated_conflict_cells -- --exact --nocapture` | Stabilizing proof for compressed rows, metadata, aliases, externals, lex modes, and conflict-cell preservation in focused fixtures; full generated-language roundtrip coverage and full Tree-sitter parity remain future work. |
| Generated parse errors expose structured spans, expected tokens, and no-panic bad-input behavior. | Stabilizing | `SUPPORT_TIERS.md`; `ADZE-SPEC-0005` | `cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_unexpected_eof_expected_field_is_populated -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_bad_inputs_return_errors_without_panicking -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,glr,serialization,ts-compat" --test recovery_matrix generated_object_like_bad_input_matrix_preserves_document_diagnostics_and_json -- --exact --nocapture` | Stabilizing; object-like document/JSON recovery proof now covers separator, UTF-8, multiline value, and multiline EOF cases. Focused external-scanner recovery proof exists in the Experimental external-scanners row; corpus-wide external-scanner recovery parity remains future work. |
| External scanners dispatch parser-v4 tokens with preserved byte spans and text in focused canaries. | Experimental | `SUPPORT_TIERS.md`; `ADZE-SPEC-0005` | `cargo test -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_parser_with_external_scanner -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_external_scanner_rejects_token_not_in_valid_symbols -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_external_scanner_parse_document_bad_input_returns_diagnostic_document -- --exact --nocapture`; `cargo test --manifest-path example/Cargo.toml external_word_example::tests::generated_external_grammar_bad_input_matrix_returns_diagnostic_document --features pure-rust -- --exact --nocapture`; `scripts/ci-product.sh --dry-run`; `cargo test -p adze --features external_scanners` | Experimental; focused dispatch/span proof, direct parser-v4 diagnostic-document proof, and generated external-token grammar diagnostic-document matrix proof with `parse()`/`parse_document()` diagnostic agreement. These focused commands are registered in the broad advisory `ci-product.sh` lane. Stable public scanner API claims remain future work. |
| `AdzeDocument` is the native parse-product boundary for document-oriented tooling. | Stabilizing | `ADZE-SPEC-0003`; `ADZE-ADR-0001`; `SUPPORT_TIERS.md` | `cargo test -p adze --features "pure-rust,ts-compat" --test adze_document_alpha -- --nocapture`; `cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_parse_document_ast_matches_parse -- --exact --nocapture`; `cargo test -p adze --features "pure-rust,serialization" --test adze_document_json -- --nocapture`; `cargo test -p downstream-demo -- --nocapture` | Stabilizing generated `parse_document()` tooling boundary; not a stable public API yet. |
| Incremental document lifecycle records full-reparse fallback metadata. | Experimental | `ADZE-SPEC-0009`; `SUPPORT_TIERS.md` | `cargo test -p adze --features incremental_glr reparse_fallback_metadata -- --nocapture` | Honest fallback metadata only; no stable incremental reuse, changed-range, or performance claim. |
| Typed CST wrappers are generated views over document node IDs and edge fields. | Experimental | `ADZE-SPEC-0004`; `ADZE-ADR-0001`; `SUPPORT_TIERS.md` | `cargo test -p adze --features pure-rust --test typed_cst_generated_document -- --nocapture`; `cargo test -p adze-tablegen typed_cst_generator -- --nocapture` | Experimental Rust-native syntax layer; no visitor/rewriter or broad parity matrix yet. |
| Tree-sitter compatibility projects from native document/schema data. | Stabilizing | `ADZE-SPEC-0006`; `docs/reference/tree-sitter-compatibility.md`; `SUPPORT_TIERS.md` | `cargo test -p adze --features "pure-rust,glr,ts-compat" --test ts_compat_selected_tree -- --nocapture`; `cargo test -p adze --features "pure-rust,ts-compat,query" --test ts_compat_imported_shape_smoke -- --nocapture`; `cargo test -p adze --features "pure-rust,ts-compat" --test ts_compat_node_types -- --nocapture` | Stabilizing selected-tree subset; not full Tree-sitter API, grammar-corpus, or query parity. |
| Query compatibility exposes a documented Tree-sitter-like subset. | Stabilizing | `ADZE-SPEC-0013`; `docs/reference/query-compatibility.md`; `SUPPORT_TIERS.md` | `cargo test -p adze --features query --example query_highlighting -- --nocapture`; `cargo run -p adze --features query --example query_highlighting`; `cargo test -p adze --features query --lib query -- --nocapture`; `cargo test -p adze --features "pure-rust,ts-compat,query" --test query_differential -- --nocapture` | Stabilizing for the documented subset; example receipts cover highlighting ranges, source-aware captures, byte/root cursor options, and the differential matrix covers wrong-field rejection plus quantifier-tail and literal-token fixtures. Directives, full parity, and GLR-forest-wide matching remain future work. |
| Native document JSON uses an experimental schema-tagged envelope. | Experimental | `ADZE-SPEC-0008`; `ADZE-ADR-0004`; `SUPPORT_TIERS.md` | `cargo test -p adze --features "pure-rust,serialization" --test adze_document_json -- --nocapture`; `cargo test -p adze --features "pure-rust,serialization,glr" --test adze_document_json parse_document_json_serializes_glr_ambiguity_summary -- --exact --nocapture` | Experimental `adze.document.v1`; not yet a stable CLI/WASM schema contract. |
| CLI project scaffolding and document-output smoke checks are product-shaped tools. | Stabilizing | `SUPPORT_TIERS.md`; `cli/README.md` | `cargo test -p adze-cli test_init_default_cwd_generates_buildable_project -- --exact --nocapture`; `cargo test -p adze-cli test_init_generates_buildable_project -- --exact --nocapture`; `cargo test -p adze-cli getting_started_quickstart_builds_parses_and_reports_diagnostics -- --exact --nocapture`; `cargo test -p adze-cli test_parse_static_tree_mode_emits_document_backed_tree -- --exact --nocapture`; `cargo test -p adze-cli test_parse_static_sexp_mode_emits_document_backed_sexp -- --exact --nocapture`; `cargo test -p adze-cli test_parse_static_json_mode_emits_document_json -- --exact --nocapture`; `cargo test -p adze-cli test_parse_static_dot_mode_emits_document_backed_graph -- --exact --nocapture`; `cargo test -p adze-cli test_parse_document_projection_modes_emit_schema_envelopes -- --exact --nocapture`; `cargo test -p adze-cli parse_document_json_modes_emit_recovery_diagnostics -- --exact --nocapture`; `cargo test -p adze-cli cargo_install_adze_cli_claims_stay_release_surface_bounded -- --exact --nocapture`; `cargo test -p adze-cli first_pages_start_from_the_released_packages -- --exact --nocapture`; `cargo test -p adze-cli --test first_hour_journey checkout_first_hour_journey_init_build_test_parse_query_diagnostics -- --exact --nocapture`; `just package-local adze-cli` | Stabilizing for starter, static selected-tree/document-output smoke behavior, local CLI package verification, and claim boundaries for `cargo install adze-cli` and the released versions that the first pages name; still not a stable CLI/WASM schema contract or crates.io install/dependency-resolution claim. |
| Primitive CFG nullable/FIRST/FOLLOW agrees between the independent Python reference and the Rust driver on 13 primitive cases. | Advisory | `SUPPORT_TIERS.md`; `KNOWN_RED.md`; `conformance/receipts/cfg.nullable_first_follow.v1/receipt.md` | `python conformance/comparator/comparator.py --corpus conformance/cases/cfg.nullable_first_follow.v1/corpus.json --pyref reference/python --rust-checkout . --out-dir conformance/receipts/cfg.nullable_first_follow.v1` | Advisory local proof only at `8b724ce4` (13/13 per engine); no CI lane, no normalization, generated-parser, or full-language claim (#973–#977). |
| WASM compiles for the demo target, and the demo's arithmetic grammar parses under Node.js. | Advisory | `SUPPORT_TIERS.md`; `KNOWN_RED.md` | `cargo check --manifest-path wasm-demo/Cargo.toml --target wasm32-unknown-unknown`; `wasm-demo/build.sh && node wasm-demo/check.mjs` | One small grammar with the LR engine; the `glr` feature, external scanners and browsers are not covered. |
| Benchmarks use documented parser/projection fixture families and compile on explicit benchmark lanes. | Advisory | `SUPPORT_TIERS.md`; `benchmarks/README.md`; `docs/perf/baselines.md` | `cargo run -q -p xtask -- perf-receipt --profile product-smoke`; `cargo test -p adze-benchmarks --test verify_fixture_parsing verify_parse_bench_uses_real_parser_workload -- --exact --nocapture`; `cargo test -p adze-benchmarks --test verify_fixture_parsing verify_benchmark_fixture_families_are_documented -- --exact --nocapture`; `cargo test -p adze-benchmarks --test verify_fixture_parsing verify_benchmark_inventory_is_exhaustive -- --exact --nocapture`; `cargo bench -p adze-benchmarks --bench document_projection --no-run` | Benchmark evidence is manual/scheduled and advisory; compile-only projection benchmark proof is not a throughput or regression-threshold claim. |

## Read a Product Proof result

Open the [Product Proof workflow](../../.github/workflows/product-proof.yml)
for the commit you are reviewing. Check the event and the individual jobs
before interpreting `Product Proof Result`.

| Event | Work selected |
| --- | --- |
| Ready pull request | Detect affected paths and check the canary plan with a dry run. A draft skips these steps. |
| Merge group | Compare the queue base with the integration commit. A change to a listed product input selects the Linux and Windows jobs. Otherwise path detection can record a skip. |
| Weekly schedule or manual dispatch | Run the native jobs. The schedule and manual `lane=all` also run the broader advisory checks. |

Both of these merge groups passed the required aggregate check.

- [Run 50606603447](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/50606603447)
  tested `3597b75e`. The CLI checks included 79 named tests on
  [Linux](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/50606603447/job/156153401346)
  and 81 on [Windows](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/50606603447/job/156153401306).
- [Run 50619280247](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/50619280247)
  checked `bc83f471` and skipped both native jobs. It supplies no native
  test results for that commit.

For a candidate, match the checkout and the actual test names to the
change. Keep results for a pull request head separate from those for
the integration commit. For [package-wide tests](../reference/verification.md#download-package-wide-results),
match the manual run's commit, command and retained output to the claim.

## Promotion Rules

- A README Stable claim needs a matching [support row](SUPPORT_TIERS.md)
  and a repeatable proof command.
- Changes to support levels require evidence, limitations, matching
  README and book wording, and a rollback plan in the support ledger.
  The aggregate result alone cannot promote a feature.

### Historical hosted results

- [June 5, 2026](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/27025600278)
  recorded PR #741 head `d8d24b34`. The stable job `79764814421` passed in
  3m44s and the aggregate job `79767362834` passed. The advisory job
  skipped. The [post-merge policy run](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/27026436572)
  passed at `95c41dc9`.
- [May 19, 2026](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/26104726428)
  ran on main after PR #281. The stable job passed in 3m02s and the
  advisory job skipped.

## Related Artifacts

- `docs/status/SUPPORT_TIERS.md` - authoritative tier and proof ledger.
- `docs/status/PRODUCT_OBJECTIVE_AUDIT.md` - objective-to-proof completion
  audit and remaining non-completion reasons.
- `docs/specs/ADZE-SPEC-0011-product-proof-and-support-tiers.md` - behavior
  contract for Stable claim proof.
- `scripts/ci-product-stable.sh` - bounded Stable README product canaries.
- `scripts/ci-product.sh` - broad advisory product canaries.
- `docs/status/KNOWN_RED.md` - exclusions and non-required surfaces.
- `docs/specs/ADZE-SPEC-0003-canonical-parse-document.md` - native document
  contract.
- `docs/specs/ADZE-SPEC-0008-json-cli-wasm-projections.md` - serialized
  projection contract.
