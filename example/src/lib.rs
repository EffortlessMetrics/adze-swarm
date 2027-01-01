//! Compiled grammar examples for docs and cookbook recipes.
//!
//! Support-tier note: these examples demonstrate Stable typed parsing; list and
//! word-grammar repetition surfaces remain as documented in
//! `docs/product/GENERATED_GRAMMAR_FEATURE_MATRIX.md` and
//! `docs/status/SUPPORT_TIERS.md`. Do not broaden claims without a proof row.
// Ensure only one backend is enabled
#[cfg(all(feature = "pure-rust", feature = "c-backend"))]
compile_error!("Enable exactly one backend: 'pure-rust' OR 'c-backend'.");

// Re-export modules that contain grammars
pub mod ambiguous;
pub mod ambiguous_expr;
pub mod arithmetic;
pub mod block_values;
pub mod boolean_expr;
pub mod csv_list;
pub mod dangling_else;
pub mod dynamic_precedence;
pub mod edit_boundaries;
pub mod external_word_example;
pub mod fallible_transforms;
#[cfg(all(test, feature = "pure-rust"))]
pub mod field_test;
pub mod fielded_ambiguous_schema_contract;
pub mod fielded_cardinality_contract;
pub mod fielded_precedence_typed_cst_contract;
pub mod fielded_repeat_left_recursion_contract;
pub mod fielded_typed_cst_contract;
pub mod ini_file;
pub mod json_like;
pub mod keyword_order;
pub mod lambda_calculus;
pub mod named_separators;
pub mod native_failure_facts_1030;
pub mod nested_generics;
pub mod nested_operator_precedence;
pub mod object_like_contract;
pub mod operator_levels;
pub mod optionals;
pub mod performance_test;
pub mod postfix_precedence;
pub mod reduce_reduce;
pub mod regex_grammar;
pub mod repetitions;
pub mod right_associative_power;
#[cfg(feature = "pure-rust")]
pub mod scanned_outline;
pub mod shared_literals;
pub mod statements;
pub mod streaming_lex_modes;
pub mod test_precedence;
pub mod test_whitespace;
pub mod trailing_separators;
pub mod typed_ast_contract;
pub mod words;

// Tree-sitter compatibility language helpers
pub mod native_extra_provenance_1191;
#[cfg(all(feature = "ts-compat", feature = "pure-rust"))]
pub mod ts_langs;

#[cfg(all(test, feature = "pure-rust"))]
pub mod character_classes;
