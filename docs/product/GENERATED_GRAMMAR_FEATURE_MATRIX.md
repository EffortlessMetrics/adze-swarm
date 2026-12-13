# Generated Grammar Feature Matrix

Status: active
Owner: runtime/product
Created: 2026-10-21
Linked issue: #876
Support-tier map: ../status/SUPPORT_TIERS.md

This matrix answers one user question: "Which Rust type and annotation shapes
can I rely on in a generated grammar, and what evidence proves each one?" It
is not a support-tier promotion by itself. Support tiers in
`docs/status/SUPPORT_TIERS.md` remain the sole source of truth for public
stability claims; rows below link to that file instead of restating tiers.

## Rules

- A row is `Proved` only when a checked-in test asserts the exact typed
  AST/CST value, not merely parse success.
- Unproved constructs stay visible as `Gap` or `Blocked` rows. Do not mark an
  unproved construct supported, and do not adjust snapshots to make a failing
  construct look proved (issue #876 rollback rule).
- Adding a future supported annotation requires adding or updating a matrix
  row and its proof command.
- Proof for every `Proved` row in PR-1 is:
  `cargo test -p adze --features pure-rust --test generated_grammar_matrix -- --nocapture`

## Proved rows (PR-1)

| Construct | Fixture | Expected typed shape | Engine | Status |
| --- | --- | --- | --- | --- |
| Regex leaf + transform closure (`\d+` -> `i32`) | `example/src/typed_ast_contract.rs` | `parse("42") == Expr::Number(42)` | pure-rust | Proved (`test_regex_leaf_transform_valid_number_exact_value`) |
| Word class, literal separator and hexadecimal leaf | `tool/tests/lexer_admission.rs` | `A_:09af` yields key `A_` and value `09af` at bytes `3..7` through typed and document extraction | pure-rust | Covered by a downstream build and run |
| Unsupported compound or zero-width lexical pattern | `tool/tests/lexer_admission.rs` | Generation refuses `[0-9a-f]+(-[0-9a-f]+)*` and `\s*` before writing parser files. See [author diagnostics](../reference/diagnostics-and-recovery.md#lexer-errors-during-generation). | shared generation before LR/GLR dispatch | Rejection covered. General regex syntax remains outside the subset. |
| Tuple enum variant + `Box<T>` recursion + `#[adze::prec_left(1)]` | `example/src/typed_ast_contract.rs` | `1 + 2 + 3` parses as left-nested `Add(Add(1, 2), 3)` | pure-rust | Proved (`test_tuple_variant_box_recursion_prec_left_exact_shape`) |
| Right-associative binary operator (`#[adze::prec_right(1)]`) | `example/src/right_associative_power.rs` | `2^3^4` yields `Pow(2, Pow(3, 4))` from both `parse()` and the diagnostic-free document AST | pure-rust, deterministic LR | Proved (`test_prec_right_power_exact_shape`) |
| Extras (whitespace) skipped around tokens | `example/src/typed_ast_contract.rs` | `"  1   +   2  "` equals the unspaced `Add(1, 2)` value | pure-rust | Proved (`test_extras_whitespace_skipped_exact_value`) |
| Named-field struct variants + two precedence levels | `example/src/fielded_precedence_typed_cst_contract.rs` | `1 + 2 * 3` parses as `Add { left: 1, right: Mul { left: 2, right: 3 } }` | pure-rust | Proved (`test_named_fields_precedence_levels_exact_shape`) |
| `parse()` / `parse_document().ast()` agreement | `example/src/fielded_precedence_typed_cst_contract.rs` | Document-extracted AST equals the typed `parse()` value for `1 + 2 * 3` | pure-rust | Proved (`test_parse_and_document_when_clean_input_ast_agrees`) |
| Fallible leaf transforms (`try_transform`, #864) | `example/src/typed_ast_contract.rs`, `example/src/fallible_transforms.rs` | Valid values keep exact typed shape; overflowing digits return `ConversionFailed` over the token byte range from `parse()`, `parse_document().ast()`, and node-targeted extraction | pure-rust | Proved (`test_fallible_transform_overflow_structured_error`; sibling harness `runtime/tests/fallible_transforms.rs`) |
| `Option<T>` and optional fields | `example/src/optionals.rs` | Present/absent combinations of `Option<i32>`, `Spanned<Option<Number>>`, and `Option<()>` return exact values; nested span is the value range or zero-width when absent; optional-leaf overflow is `ConversionFailed` over the token range | pure-rust | Proved (`test_optional_fields_exact_values_and_overflow`) |
| Delimited non-empty repetition (`Spanned<Vec<Spanned<String>>>`, comma) | `example/src/csv_list.rs` | `alpha, beta` yields exact `[("alpha",(0,5)),("beta",(7,11))]`, container `(0,11)`; empty/leading/trailing delimiters rejected | pure-rust | Proved (`test_delimited_nonempty_repetition_exact_values`) |

## Gap and blocked rows (not supported claims)

| Construct | Status | Evidence / blocker |
| --- | --- | --- |
| Undelimited `Vec<T>` repetition | Gap | `example/src/repetitions.rs` exists; no exact-value matrix proof yet. |
| Keyword-versus-identifier (word tokens) | Gap | `example/src/words.rs` exists; keyword/identifier interaction is not proved by exact values here. |
| Fields/aliases cardinality in node schema | Blocked by #863 | Semantic schema work in #863 is open; `node_types`-style cardinality is not yet derived from the grammar contract. |
| Numeric transform overflow | Proved via fallible transforms row | Digit strings beyond `i32` range return a structured `ConversionFailed` diagnostic when the leaf uses `try_transform`; unwrapping `transform` closures remain the caller's responsibility. |
| Fallible transforms on the tree-sitter backend | Gap | The macro generates the same fallible extraction mode for the non-pure-rust backend, but no exact-value proof runs there yet; only the pure-rust row above is proved. |
| Invalid annotation diagnostics | Gap | The trybuild-style proof is not wired as a blocking harness; invalid combinations do not yet have bounded compile-diagnostic proof in this matrix. |
| External tokens/scanners | Gap (honest tier in SUPPORT_TIERS) | Kept at the tier stated in `docs/status/SUPPORT_TIERS.md`; not part of the generated-grammar contract proved here. |
| Hidden/inline rules, supertypes, empty/nullable productions | Gap | No exact-value proof in this PR; rows stay visible until fixtures prove them. |

## Follow-up rule

Each subsequent slice moves exactly one `Gap` row to `Proved` by adding an
exact-value test to `runtime/tests/generated_grammar_matrix.rs` (or a named
sibling harness) and updating this table in the same PR. Issue #876 stays
open until every selected 0.10.0 row is either `Proved` or explicitly
excluded with a named blocker.
