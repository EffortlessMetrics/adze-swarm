# Known red

**Last updated:** 2027-01-01
**Update scope:** The crates.io install of 0.10.0, checked on Linux x86_64 only.
On 2026-12-30: the limits users meet, the checks skipped or failing in
advisory lanes, and the generated replay result (#873). The existing exclusions
and historical results keep their original scope.

**2026-11-29:** Exclusion audit against actual `.github/workflows/`, `Cargo.toml`, `runtime/fuzz/Cargo.toml`, and `scripts/ci-supported.sh` at `d2791474`; stale fuzz, deployment, and manifest-warning rows corrected below. Primitive CFG conformance exclusion and regenerated 13-case receipt at `8b724ce4` (#973–#977, #873) also reconciled. Product canary rows were not requalified by this update.

This file tracks intentional exclusions from the supported lane:

- Required `adze-swarm` PR gates: `Rust Small Result` and `Product Proof Result` in GitHub checks
- Supported local/product proof: `just ci-supported`
- Lane classification: [CI_LANES.md](../../.github/CI_LANES.md)

`just ci-supported` also runs
[`scripts/check-generated-views.sh`](../../scripts/check-generated-views.sh).
It requires separate named passes for the generated LR-only and GLR-enabled
entry points, streaming depth, and native failure projections including JSON
(#896, #898, #1030). These opt-in executables can select zero tests in the
default workspace run. The 2,048-case generated mutation replay remains a
separate command under #1071.

[`scripts/check-selected-trees.sh`](../../scripts/check-selected-trees.sh)
runs the projection matrix, generated compatibility comparisons, field
consumers and storage checks by name under `just ci-supported`
(#870, #878, #901, #1061). This profile
enables the grammar fixtures, document queries, serialization and GLR. The
required names include the trivia cases, selected GLR comparison and three
annotated field cases. The five storage checks cover the allocation counter,
shared clones, traversal of all three outcomes, compatibility view allocation
and native query capture IDs on a deep complete document. A default build can
select zero storage tests. The builder separately checks the same field
expectations on both table layouts in
[`annotated_field_schema`](../../tool/tests/annotated_field_schema.rs).
Within the selected-tree script only the shared JSON fixtures compare two
independent parsers. The other cases check Adze's own projections and metadata.
The script first checks the standalone example's locked dependencies for
the current host (#1058). The package-wide workflow still fetches for all
targets and runs the separate example tests.

Rule: if something is excluded from the supported lane, it must be listed here with:
- what is excluded
- why
- how it becomes supported (or why it won't)

Support tiers and proof commands for major surfaces are tracked in [`docs/status/SUPPORT_TIERS.md`](./SUPPORT_TIERS.md). The post-queue correctness proof plan is tracked in [`docs/status/CORRECTNESS_PUSH.md`](./CORRECTNESS_PUSH.md).

---

## ✅ Previously broken — now fixed

### `adze` (runtime) crate — RESOLVED
- **Was:** `cargo check -p adze` failed with ~20 errors (lifetime, type, borrow-checker issues).
- **Fixed:** All compile errors resolved. `cargo check -p adze` passes. `cargo fmt` and `cargo clippy` clean.
- **Date:** 2026-03-04

### Core pipeline crates
- `adze-ir`, `adze-glr-core`, `adze-tablegen`, `adze-common`, `adze-macro`, `adze-tool` all pass `cargo check`, `cargo clippy`, and `cargo test`.

---

## What the supported lane covers

`ci-supported` currently checks the **core pipeline** (8 crates: `adze`, `adze-macro`, `adze-tool`, `adze-common`, `adze-ir`, `adze-glr-core`, `adze-tablegen`, `adze-engine`):

- `scripts/fmt-workspace.sh --check` for the declared workspace-member formatting proof. This replaces the intended `cargo fmt --all --check` release check with per-member invocations so Windows does not fail before rustfmt starts.
- `cargo clippy` (supported crates, `-D warnings`)
- `cargo test` (supported crates: lib, tests, bins)
- `adze-glr-core` doctests with `serialization` feature
- The comparison of `adze-engine` with Tree-sitter's C library 0.27.3 for JSON
  (`cargo test --manifest-path engine/parity/Cargo.toml`)
- Strict Rustdoc for these crates with all features, and the samples in the
  guides (`cargo test -p xtask --test guide_samples`)
- Clippy for the `tree-sitter-c2rust` runtime and for `example/`, and
  `cargo check --all-features --all-targets` for these crates
- `cargo run -q -p xtask -- check-no-panic-family --mode blocking-ceiling` before the
  proof above (#867): unreceipted production panic-family debt may not exceed the
  audited ceiling in `policy/no-panic-production-ceiling.toml`, and allowlist
  receipts may not be stale or expired. Test-only and dev-only debt stay advisory.
  This is a scoped static debt policy, not a panic-freedom claim; see
  [`docs/NO_PANIC_POLICY.md`](../NO_PANIC_POLICY.md).
- `just check-dev-tools` runs the [offline book check](../../CONTRIBUTING.md#check-the-book)
  and its regression tests. It checks the golden reference helper with
  temporary files and a stand-in for the Tree-sitter CLI. The language
  comparisons remain advisory. It also checks the contributor guidance
  and runs the xtask package preview and lint regressions with a dry run, stand-ins for
  Cargo and Git, and a disposable Git repository. On POSIX with Make, the
  guidance checks also exercise the Make recipes and sample pre-push hook
  with stand-ins for Cargo and just. The eight core crates still run the
  real Clippy command above. The preview installs no packages. The
  [policy report tests](../../CONTRIBUTING.md#read-a-policy-report) use
  temporary inputs to distinguish advisory findings from execution failures.
  The [hook checks](../../CONTRIBUTING.md#git-hooks) use temporary Git
  repositories to verify detection of disabled files before a build.
- On merge groups that change the receipt implementation, its test targets, or their shared build and routing inputs, Supported Proof enumerates and executes the complete `executed_proof` and `proof_receipts` targets once each. It also runs both if the checkout cannot establish a distinct ancestor for the merge-group base.

- Test files that need features outside the default build, run with all
  features, and the tests of `example/`. `scripts/lib/feature-gated-tests.txt`
  lists the files.
- Release metadata and the package file list of every release crate
  (`validate-release-surface.sh` and `check-publish.sh`)
- The merge queue runs this lane as four parallel parts. It also compares the
  public API records with the code (`just check-api check-api-inventory`).

This lane is intentionally bounded so it stays reliable and fast enough for day-to-day work.

**Current required status:** GREEN when both `Rust Small Result` and
`Product Proof Result` pass in `adze-swarm`. `just ci-supported` remains the
local supported/product proof. Broader feature matrices, audit, WASM, and broad
advisory product-proof checks remain optional signal unless explicitly promoted
here, in [CI_LANES.md](../../.github/CI_LANES.md), and in
[`SUPPORT_TIERS.md`](./SUPPORT_TIERS.md).

---

## Limits users meet

These limits are known and open. For what each feature supports, see
[known limitations](../reference/known-limitations.md).

- Each `adze parse` run builds the parser from the current grammar again. The
  [CLI README](../../cli/README.md#static-runner-builds-and-cache-admission)
  says where compiled dependencies are kept between runs.
- With `glr`, a grammar with conflicts whose external scanner cannot save its
  state can only add a missing token or two. At any other unexpected token it
  stops and keeps no tree. Other grammars continue after a mistake. See
  [one mistake, one error](../reference/diagnostics-and-recovery.md#one-mistake-one-error)
  ([#875](https://github.com/EffortlessMetrics/adze-swarm/issues/875)).
- Parsers have no time limit unless the caller sets one with `adze::parse_stop`,
  which needs the `pure-rust` feature.
  With `glr`, long ambiguous input can take seconds and gigabytes of memory. See
  [how large an input can I accept](../reference/known-limitations.md#how-large-an-input-can-i-accept).
- Some lists with elements that can be empty are refused. See
  [the stable surface](../reference/known-limitations.md#stable-product-surface).
- Valid input can be refused when two leaves with the same pattern can both come
  next and the later one is declared first. See
  [the stable surface](../reference/known-limitations.md#stable-product-surface)
  ([#876](https://github.com/EffortlessMetrics/adze-swarm/issues/876)).
- `AdzeDocument::reparse` always parses the whole source.
- `adze parse --dynamic` is refused in every build. No grammar library is loaded
  ([#872](https://github.com/EffortlessMetrics/adze-swarm/issues/872)).
- Imported Tree-sitter grammars can refuse files or give another tree. See
  [importing `grammar.js`](../reference/tree-sitter-compatibility.md#importing-grammarjs).
- No scheduled, pull request or merge queue job runs on macOS. A
  [manual release check](../../.github/workflows/local-release-receipt.yml)
  installs the command line there, takes a new project from `adze init` to a
  parsed file and runs C and C++ scanners. Everything else is untested on macOS.
- The modules `parser_v4`, `parser`, `node`, `pure_parser`, `pure_incremental`
  and `glr_incremental` are still in the public documentation. They are
  implementation details and can change. [#897](https://github.com/EffortlessMetrics/adze-swarm/issues/897) owns their removal.
- Agents have done the eight developer tasks. No study with human users has a
  recorded result ([#1140](https://github.com/EffortlessMetrics/adze-swarm/issues/1140)).
- No performance baseline from a fixed machine exists for 0.10.0 ([#869](https://github.com/EffortlessMetrics/adze-swarm/issues/869)).

---

## What is excluded (and why)

### Not in the supported lane (workspace members / tools)
These are intentionally excluded for now because they are prototypes, platform-sensitive, heavier than the supported contract, or still stabilizing:

- `runtime2/` (experimental proving ground; still converging, its tests are not in the merge-blocking lane, and the merge queue only checks that it compiles)
  - **Support tier:** `experimental proving ground`.
  - **Bounded expectation (as of 2026-04-26):** we only treat runtime2 as an opt-in surface for API and behavior experiments; `ci-supported` does not certify it as stable/public-primary runtime yet.
  - **Current smoke proof:** `runtime2/tests/basic.rs::language_smoke_exposes_metadata_queries` validates that a minimal language object can be constructed and queried for symbol metadata.
- `cli/`, `lsp-generator/`, `playground/`, `wasm-demo/` (tooling/prototypes)
- `golden-tests/` (useful contract, but can be heavy and multi-language)
- `benchmarks/` (signal, not merge-blocking)
- `grammars/*` (valuable, but not yet a stable published surface)
- Primitive CFG conformance (`cfg.nullable_first_follow.v1`, #973–#977)
  - **Support tier:** `Advisory` (local only).
  - **Why excluded:** no CI workflow routes it; it is not in `Rust Small Result`, `Product Proof Result`, or `just ci-supported`, and hosted receipt admission remains incomplete (#977).
  - **Bounded expectation:** the independent Python reference and candidate-built Rust `conformance_sets` driver agreed on 13/13 primitive cases at `8b724ce4` (see `SUPPORT_TIERS.md` and `conformance/receipts/cfg.nullable_first_follow.v1/receipt.md`). This is not proof of `Grammar::normalize()`, generated-parser semantics, or full-language equivalence, and the bounded observer was not in that receipt.
  - **How it becomes supported:** add routed advisory CI with pinned Python >= 3.11 and candidate identity, complete receipt admission per #977, then explicit support-tier review. Do not promote on the local receipt alone.
- `crates/*` support surfaces are not part of the required `ci-supported`
  lane unless one is also a core pipeline dependency. The 0.9
  microcrate-to-SRP collapse is complete; release readiness is guarded by
  `cargo run -q -p xtask -- check-package-boundary --release-gate`, which
  fails if a temporary owner-module migration target returns.

### Manual feature matrix (#1485)

**Manual evidence only.** Run `just matrix` from the repository root with
Bash and Python 3.10+ when checking feature combinations or preparing a
release. It calls [`scripts/test-matrix.sh`](../../scripts/test-matrix.sh).
No workflow invokes this matrix. The feature jobs in `ci.yml` have different
selections. Green required checks and `just ci-supported` leave the extended
`parse_tree_snapshots` selection unproven.

The matrix lists and runs package-wide suites, builds GLR twice and checks
several runtime profiles. `--tests` includes library tests, so row counts
overlap. Running every row on each PR would repeat expensive builds and test
execution. Keeping it manual saves that cost but allows drift between runs.

For a focused check of both GLR associations, run the same snapshot row alone.

```bash
python3 scripts/check-matrix-row.py --require snapshot_glr_forest_ambiguous_alternatives \
  "runtime (extended grammar snapshots)" \
  -p adze --features pure-rust,query,with-grammars,serialization,ts-compat \
  --test parse_tree_snapshots
```

Each selected command must complete its listed harnesses with matching names,
zero filtered tests and at least one pass. Ignored tests remain visible.
`TS_BRIDGE_TESTS=1` adds the standalone `tools/ts-bridge/Cargo.toml` suite with
`ts-ffi-raw` in a separate target directory to avoid reusing the runtime’s
bridge library. Its grammar-dependent tests also need `with-grammars` and stay
outside that row. `RUNTIME_E2E=1` adds the `runtime-e2e` profile.

On Linux, run `python3 scripts/test_matrix.py` to check the guard itself.
A future promotion could select just the snapshot row on merge groups that
change its inputs, after measuring hosted cost and demonstrating failure
on a broken selection. The other rows would still need their own evidence.

### Not in the supported lane (workflows)
These may run as optional signal (nightly/manual/canary), but are not required for merge:

- legacy fuzzing lanes (8 targets in `runtime/fuzz/fuzz_targets/`; only `fuzz_lexer_simple`, `fuzz_glr_parser`, and `fuzz_incremental_edits` run, in the `ci.yml` `Fuzz Testing` job on schedule or `workflow_dispatch` with `run_full_ci`; the other 5 targets have no CI job). All eight construct their grammar or subtrees by hand (`GLRLexer`, `GLRParser`, the subtree bridge or `adze-ir` directly) and none drives a generated parser, so none is generated-route evidence ([#1071](https://github.com/EffortlessMetrics/adze-swarm/issues/1071)). The five without a job are recorded as legacy and are deliberately not scheduled.
- generated replay (`generated-replay.yml`, schedule or `workflow_dispatch` only): the five #1071 suites plus one seeded mutation campaign of at most 2048 cases, with the seed and logs retained as an artifact. A run without a finding is evidence for those bounded cases, not proof of absence.
- wide platform matrices (`ci.yml` for Linux and cross-compilation, `windows.yml` for every workspace test on Windows; both schedule/`workflow_dispatch` only)
- Five tests of `example/` with `glr`, which
  [`ci-supported.sh`](../../scripts/ci-supported.sh) skips by name. Three compare
  error reports that differ between the two parsers (#875). Two expect the other
  reading of a lambda grammar that declares no level for `let`.
- `Advisory / Minimal Versions` in `ci.yml`. It runs
  [`check-oldest-dependencies.py`](../../scripts/check-oldest-dependencies.py),
  which builds the published crates on Linux with the oldest dependency versions
  that Cargo accepts together, then runs the downstream sample's tests.
- workflow_dispatch-only CI lanes and manual opt-ins (e.g. feature-matrix examples/burn-in paths)
- performance regression canaries (`criterion-smoke.yml` weekly/dispatch and manual `pure-rust-ci.yml` jobs)
- instruction counts (`instruction-counts.yml`, after a merge or by dispatch): a red run means that a parse needs more instructions than recorded, or that the count failed. It blocks nothing
- All other `.github/workflows/ci.yml` jobs are optional unless explicitly promoted in settings.
- Published `cargo install adze-cli` proof outside Linux. Version 0.10.0 has a
  [crates.io install receipt](../release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/published.txt)
  from Linux x86_64. No CI lane repeats it, and Windows and macOS are not covered.

---


## Product proof lanes

`Product Proof Result` is a required aggregate check. A ready pull request
runs path detection and a dry run of the canary plan. On the merge queue,
a change to a listed product input selects the Linux and Windows jobs.
Check the [event table and two real examples](PRODUCT_PROOF_MAP.md#read-a-product-proof-result)
to see which tests actually ran.

The [workflow](../../.github/workflows/product-proof.yml) runs the broader
advisory checks on the weekly schedule and on manual dispatch with
`lane=all`. Those checks cover additional surfaces outside `ci-supported`
and remain advisory. The [manual package-wide job](../../.github/workflows/package-wide-proof.yml)
also runs separately. A passing aggregate does not imply that either
advisory run took place.

Current canaries:

- `adze` runtime pure-rust typed extraction — **behavior** (`cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_left_associative_addition -- --exact --nocapture`)
- `adze` GLR ambiguous typed extraction — **behavior** (`cargo test -p adze --features "pure-rust,glr,runtime-e2e" --test test_e2e_ambiguous_grammar_glr test_ambiguous_grammar_glr_parsing -- --exact --nocapture`)
- `adze` GLR multi-conflict selection determinism — **behavior** (`cargo test -p adze --features "pure-rust,glr,runtime-e2e" --test test_e2e_ambiguous_grammar_glr generated_ambiguous_expr_multi_conflict_selection_is_deterministic -- --exact --nocapture`)
- `adze` GLR generated parser bad-input no-panic guardrail — **behavior** (`cargo test -p adze --features "pure-rust,glr,runtime-e2e" --test test_e2e_ambiguous_grammar_glr generated_glr_parser_bad_inputs_return_errors_without_panicking -- --exact --nocapture`)
- `adze` GLR generated conflict preservation — **behavior** (`cargo test -p adze --features "pure-rust,glr,runtime-e2e" --test test_e2e_ambiguous_grammar_glr test_ambiguous_grammar_conflict_generation -- --exact --nocapture`)
- `adze` GLR nested fork conflict inspection — **behavior** (`cargo test -p adze-glr-core --test conflict_inspection_comprehensive nested_fork_conflict_cells_are_detected -- --exact --nocapture`)
- `adze` GLR reduce-reduce driver canary — **behavior** (`cargo test -p adze-glr-core --test parser_driver_tests reduce_reduce_parses_despite_conflict -- --exact --nocapture`)
- `adze` GLR parser_v4 canonical conflict routing — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test parser_v4_comprehensive test_parser_v4_rejects_single_action_fork_conflict_before_parsing -- --exact --nocapture`)
- `adze` GLR dangling-else conflict preservation — **behavior** (`cargo test -p adze --features "pure-rust,glr,runtime-e2e" --test test_dangling_else_conflicts verify_conflict_preservation_behavior -- --exact --nocapture`)
- `adze` GLR dangling-else selected tree — **behavior** (`cargo test -p adze --features "pure-rust,glr,runtime-e2e" --test test_dangling_else_conflicts generated_dangling_else_selects_nearest_else_and_records_ambiguity -- --exact --nocapture`)
- `adze` structured parse diagnostics — **behavior** (`cargo test -p adze --test error_display_tests reporting_parse_with_errors_includes_source_excerpt_after_bad_input --features "pure-rust,glr" -- --exact --nocapture`)
- `adze` multiline parse diagnostic location — **behavior** (`cargo test -p adze --test error_display_tests reporting_parse_with_errors_tracks_multiline_bad_input_location_and_excerpt --features "pure-rust,glr" -- --exact --nocapture`)
- `adze` parse diagnostic byte spans — **behavior** (`cargo test -p adze --test error_display_tests reporting_parse_diagnostics_include_byte_span_for_multiline_bad_input --features "pure-rust,glr" -- --exact --nocapture`)
- `adze` parse diagnostic display excerpts — **behavior** (`cargo test -p adze --test error_display_tests reporting_parse_diagnostics_display_includes_multiline_excerpt --features "pure-rust,glr" -- --exact --nocapture`)
- `adze` generated typed parser parse diagnostics — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_bad_token_reports_source_span -- --exact --nocapture`)
- `adze` generated typed parser UTF-8 parse diagnostics — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_multibyte_bad_token_reports_utf8_byte_span -- --exact --nocapture`)
- `adze` generated typed parser EOF parse diagnostics — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_unexpected_eof_reports_zero_width_source_span -- --exact --nocapture`)
- `adze` generated typed parser expected-token diagnostics — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_unexpected_eof_lists_expected_tokens -- --exact --nocapture`)
- `adze` generated typed parser structured expected-token field — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_unexpected_eof_expected_field_is_populated -- --exact --nocapture`)
- `adze` generated typed parser expected-token set names — **behavior** (`cargo test -p adze --features pure-rust --test generated_parse_errors expected_token_sets_are_reported -- --exact --nocapture`)
- `adze` generated typed parser LR diagnostic contract — **behavior** (`cargo test -p adze --features pure-rust --test generated_parse_errors generated_typed_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated typed parser GLR-feature diagnostic contract — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated precedence arithmetic LR diagnostic contract — **behavior** (`cargo test -p adze --features pure-rust --test generated_parse_errors generated_precedence_arithmetic_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated precedence arithmetic GLR-feature diagnostic contract — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_precedence_arithmetic_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated words LR diagnostic contract — **behavior** (`cargo test -p adze --features pure-rust --test generated_parse_errors generated_words_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated words GLR-feature diagnostic contract — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_words_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated CSV-list LR diagnostic contract — **behavior** (`cargo test -p adze --features pure-rust --test generated_parse_errors generated_csv_list_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated CSV-list GLR-feature diagnostic contract — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_csv_list_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated object-like LR diagnostic contract — **behavior** (`cargo test -p adze --features pure-rust --test generated_parse_errors generated_object_like_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated object-like GLR-feature diagnostic contract — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_object_like_parser_error_contract_is_feature_stable -- --exact --nocapture`)
- `adze` generated typed parser bad-input no-panic guardrail — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_bad_inputs_return_errors_without_panicking -- --exact --nocapture`)
- `adze` generated typed parser multiline parse diagnostics — **behavior** (`cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_multiline_bad_token_reports_line_column_and_excerpt -- --exact --nocapture`)
- `adze` parser_v4 external scanner dispatch spans — **behavior** (`cargo test -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_parser_with_external_scanner -- --exact --nocapture`)
- `adze` parser_v4 external scanner valid-symbol rejection — **behavior** (`cargo test -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_external_scanner_rejects_token_not_in_valid_symbols -- --exact --nocapture`)
- `adze` parser_v4 external scanner diagnostic document — **behavior** (`cargo test -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_external_scanner_parse_document_bad_input_returns_diagnostic_document -- --exact --nocapture`)
- `adze` generated external-token recovery matrix — **behavior** (`cargo test --manifest-path example/Cargo.toml external_word_example::tests::generated_external_grammar_bad_input_matrix_returns_diagnostic_document --features pure-rust -- --exact --nocapture`)
- `adze` core parse-table serialization doctests — **behavior** (`cargo test -p adze-glr-core --features serialization --doc`)
- `adze` core parse-table serialization roundtrip — **behavior** (`cargo test -p adze-glr-core --features serialization --test serialization_v9 sv9_complex_precedence_roundtrip -- --exact --nocapture`)
- `adze` tablegen ABI compressed decode roundtrip — **behavior** (`cargo test -p adze --features "pure-rust,glr,ts-compat" --test tablegen_abi_decode_roundtrip compressed_tslanguage_decode_preserves_metadata_actions_and_fields -- --exact --nocapture`)
- `adze` tablegen ABI public symbol map roundtrip — **behavior** (`cargo test -p adze --features "pure-rust,glr,ts-compat" --test tablegen_abi_decode_roundtrip compressed_tslanguage_decode_preserves_public_symbol_map -- --exact --nocapture`)
- `adze` tablegen ABI external token metadata roundtrip — **behavior** (`cargo test -p adze --features "pure-rust,glr,ts-compat" --test tablegen_abi_decode_roundtrip compressed_tslanguage_decode_preserves_external_token_metadata -- --exact --nocapture`)
- `adze` tablegen ABI lex mode roundtrip — **behavior** (`cargo test -p adze --features "pure-rust,glr,ts-compat" --test tablegen_abi_decode_roundtrip compressed_tslanguage_decode_preserves_lex_modes -- --exact --nocapture`)
- `adze` tablegen ABI combined metadata roundtrip — **behavior** (`cargo test -p adze --features "pure-rust,glr,ts-compat" --test tablegen_abi_decode_roundtrip combined_tslanguage_decode_preserves_metadata_fields_aliases_externals_and_lex_modes -- --exact --nocapture`)
- `adze` tablegen ABI conflict decode preservation — **behavior** (`cargo test -p adze --features "pure-rust,glr,runtime-e2e,ts-compat" --test test_e2e_ambiguous_grammar_glr tablegen_abi_decode_preserves_generated_conflict_cells -- --exact --nocapture`)
- `adze` tablegen ABI alias decode preservation — **behavior** (`cargo test -p adze --features "pure-rust,glr,ts-compat" --test tablegen_abi_decode_roundtrip compressed_tslanguage_decode_preserves_alias_sequences -- --exact --nocapture`)
- `adze-tablegen` node-types rule-name preservation — **behavior** (`cargo test -p adze-tablegen --test static_language_gen_comprehensive generate_node_types_preserves_rule_names -- --exact --nocapture`)
- `adze-tablegen` alias ABI pointer/data preservation — **behavior** (`cargo test -p adze-tablegen --test alias_handling_comprehensive alias_abi_emits_non_null_pointers_when_counters_nonzero -- --exact --nocapture`)
- `adze-tablegen` sparse production LHS ABI preservation — **behavior** (`cargo test -p adze-tablegen --test production_id_comprehensive edge_sparse_production_ids_emit_dense_production_lhs_index -- --exact --nocapture`)
- README arithmetic quickstart clean-room parse and diagnostics — **behavior** (`cargo test -p adze-cli readme_arithmetic_quickstart_builds_and_runs -- --exact --nocapture`)
- Getting Started quickstart clean-room parse and diagnostics — **behavior** (`cargo test -p adze-cli getting_started_quickstart_builds_parses_and_reports_diagnostics -- --exact --nocapture`)
- Book quickstart clean-room parse and diagnostics — **behavior** (`cargo test -p adze-cli book_quickstart_builds_parses_and_reports_diagnostics -- --exact --nocapture`)
- Checked-in downstream quickstart sample — **behavior** (`cargo test -p downstream-demo -- --nocapture`)
- `adze` typed AST repeated-parse determinism — **behavior** (`cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_repeated_parse_is_deterministic -- --exact --nocapture`)
- `adze-cli` default-cwd init/check smoke — **behavior** (`cargo test -p adze-cli test_init_default_cwd_generates_buildable_project -- --exact --nocapture`)
- `adze-cli` clean-room init dependency smoke — **behavior** (`cargo test -p adze-cli test_init_cargo_toml_references_adze_dependency -- --exact --nocapture`)
- `adze-cli` check rejects non-grammar Rust files — **behavior** (`cargo test -p adze-cli test_check_rejects_file_without_adze_grammar -- --exact --nocapture`)
- `adze-cli` stats rejects non-grammar Rust files — **behavior** (`cargo test -p adze-cli test_stats_rejects_file_without_adze_grammar -- --exact --nocapture`)
- `adze-cli` dynamic parse rejected before any library load — **behavior** (`cargo test -p adze-cli --test cli_test test_parse_dynamic_rejected_before_loading_any_library -- --exact --nocapture`)
- `adze-cli` parse help output-mode documentation — **behavior** (`cargo test -p adze-cli test_parse_help_documents_available_modes -- --exact --nocapture`)
- `adze-cli` static document projection output modes — **behavior** (`cargo test -p adze-cli test_parse_document_projection_modes_emit_schema_envelopes -- --exact --nocapture`)
- `adze-cli` document JSON recovery diagnostics — **behavior** (`cargo test -p adze-cli parse_document_json_modes_emit_recovery_diagnostics -- --exact --nocapture`)
- `adze-tool` test command rejects corpus without parser execution — **behavior** (`cargo test -p adze-tool --test cli_test test_test_command_rejects_corpus_without_parser -- --exact --nocapture`)
- `adze-golden-tests` JavaScript canary — **behavior** (`cargo test -p adze-golden-tests javascript_canary_expression_golden --features javascript-grammar -- --nocapture`)
- benchmark arithmetic fixture validity — **behavior** (`cargo test -p adze-benchmarks --test verify_fixture_parsing verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar -- --exact --nocapture`)
- benchmark parse_bench real parser workload — **behavior** (`cargo test -p adze-benchmarks --test verify_fixture_parsing verify_parse_bench_uses_real_parser_workload -- --exact --nocapture`)
- `adze-benchmarks` canary — **compile-only** (`cargo bench -p adze-benchmarks --no-run`)
- `wasm-demo` canary — **compile-only** (`cargo check --manifest-path wasm-demo/Cargo.toml --target wasm32-unknown-unknown`)
- grammar metadata smoke (`adze-python`) — **behavior** (`cargo test -p adze-python test_python_language_exists -- --exact --nocapture`)
- `runtime2` metadata canary — **behavior** (`cargo test --manifest-path runtime2/Cargo.toml --features test-utils --test basic language_smoke_exposes_metadata_queries -- --exact --nocapture`)
- governance/BDD grid owner smoke (`adze-bdd-governance-core`) — **behavior** (`cargo test -p adze-bdd-governance-core --lib grid::tests::progress_summary_reports_counts -- --exact --nocapture`)

Notes:
- This lane intentionally does not provide full product proof; it is bounded canary signal only.
- Compile-only canaries remain only where the current truthful claim is compile/no-run signal, notably benchmarks and WASM. The required supported proof also runs the WASM demo's parser under Node.js.
- `Product Proof Result` is the required README-stable claim gate; do not
  require the path-selected `ci-product stable canaries` implementation job
  directly.
- If a selected stable canary is red, `Product Proof Result` fails and blocks
  merge. If a broad `ci-product advisory canaries` check is red on schedule or
  manual dispatch, it remains non-blocking due to workflow `continue-on-error:
  true`.

## Exclusion audit (2026-11-29, at `d2791474`)

| Exclusion | Verdict | Evidence |
|---|---|---|
| `runtime2/`, `cli/`, `lsp-generator/`, `playground/`, `wasm-demo/`, `golden-tests/`, `benchmarks/`, `grammars/*`, `crates/*` | Still real | All directories exist; none is in the 7-crate `scripts/ci-supported.sh` list. Several appear only as bounded product canaries below. |
| Fuzzing | Real, count corrected | 8 targets (above); `ci.yml` triggers are only `schedule` + `workflow_dispatch`. |
| Generated replay | Added 2026-12-25 | `generated-replay.yml` has only `schedule` + `workflow_dispatch` triggers; advisory, not a merge gate. The [scheduled run of 2026-12-30](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52671759695) passed at `efe7b4fb`. |
| Wide matrices / dispatch-only / perf canaries | Still real | `ci.yml`, `criterion-smoke.yml`, `pure-rust-ci.yml` triggers/jobs as corrected above. |
| Deployment (mdBook/pages) | Stale — removed | No workflow in `.github/workflows/` (19 files) references mdBook, Pages, or deployment. |
| Other `ci.yml` jobs optional | Still real | `.github/settings.yml` requires only `Rust Small Result` and `Product Proof Result`. |
| Excluded-lane witness | Passes | `cargo test --manifest-path runtime2/Cargo.toml --features test-utils --test basic language_smoke_exposes_metadata_queries -- --exact`: exit 0, 1 passed / 0 failed / 6 filtered out. The exclusion is a support-tier choice, not a known failure. |

## Known warnings (non-blocking)

- ~~`rustdoc::private_intra_doc_links` warning in `adze` (runtime) crate doc build~~ — **Resolved.** 0 rustdoc warnings across supported crates.
- ~~`unused manifest key` warnings in `lsp-generator/Cargo.toml` and `wasm-demo/Cargo.toml`~~ — **Resolved/removed 2026-11-29.** `cargo metadata --no-deps` on `d2791474` emits no such warning. Both are workspace members excluded from `ci-supported` (not workspace-`exclude`d; the workspace `exclude` list is only `runtime/fuzz`, `tools/ts-bridge`, `example`).

---

## How something graduates into the supported lane

To add a crate/workflow to the supported lane, it must be:
- reproducible on a normal dev machine
- stable across the supported toolchain/MSRV
- bounded in time/resources
- behavior-proven, not just compile-proven
- documented (how to run it locally; common failure modes)

When you add something to `ci-supported`, update this file in the same PR.
