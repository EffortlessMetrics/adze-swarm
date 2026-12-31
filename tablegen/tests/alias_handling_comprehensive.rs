#![allow(deprecated)] // `LanguageBuilder::generate_language`
#![allow(
    clippy::needless_range_loop,
    reason = "property and comprehensive tests use index-based loops to exercise table positions and boundary cases"
)]

//! Comprehensive tests for alias handling in adze-tablegen.
//!
//! Covers:
//! - Grammar-level `alias_sequences` and `max_alias_sequence_length`
//! - ParseTable-level `alias_sequences` (Vec<Vec<Option<SymbolId>>>)
//! - ABI/validation structs: `alias_count`, `alias_map`, `alias_sequences`,
//!   `max_alias_sequence_length`
//! - LanguageBuilder / serializer / AbiLanguageBuilder defaults
//! - Interaction with production IDs and fields

use std::collections::BTreeMap;

use adze_glr_core::{GotoIndexing, LexMode, ParseTable};
use adze_ir::builder::GrammarBuilder;
use adze_ir::{AliasSequence, Grammar, ProductionId, SymbolId};
use adze_tablegen::abi_builder::AbiLanguageBuilder;
use adze_tablegen::generate::LanguageBuilder;
use adze_tablegen::serializer::{SerializableLanguage, serialize_language};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const INVALID: adze_ir::StateId = adze_ir::StateId(u16::MAX);

/// Construct a minimal ParseTable suitable for unit-level alias tests.
fn make_empty_table(states: usize, terms: usize, nonterms: usize, externals: usize) -> ParseTable {
    let states = states.max(1);
    let eof_idx = 1 + terms + externals;
    let nonterms_eff = if nonterms == 0 { 1 } else { nonterms };
    let symbol_count = eof_idx + 1 + nonterms_eff;

    let actions = vec![vec![vec![]; symbol_count]; states];
    let gotos = vec![vec![INVALID; symbol_count]; states];

    let start_symbol = SymbolId((eof_idx + 1) as u16);
    let eof_symbol = SymbolId(eof_idx as u16);
    let token_count = eof_idx - externals;

    let mut symbol_to_index: BTreeMap<SymbolId, usize> = BTreeMap::new();
    for i in 0..symbol_count {
        symbol_to_index.insert(SymbolId(i as u16), i);
    }
    let mut nonterminal_to_index: BTreeMap<SymbolId, usize> = BTreeMap::new();
    nonterminal_to_index.insert(start_symbol, start_symbol.0 as usize);

    let mut index_to_symbol = vec![SymbolId(0); symbol_count];
    for (symbol_id, index) in &symbol_to_index {
        index_to_symbol[*index] = *symbol_id;
    }

    let lex_modes = vec![
        LexMode {
            lex_state: 0,
            external_lex_state: 0,
        };
        states
    ];

    ParseTable {
        action_table: actions,
        goto_table: gotos,
        rules: vec![],
        state_count: states,
        symbol_count,
        symbol_to_index,
        index_to_symbol,
        nonterminal_to_index,
        symbol_metadata: vec![],
        token_count,
        external_token_count: externals,
        eof_symbol,
        start_symbol,
        initial_state: adze_ir::StateId(0),
        lex_modes,
        extras: vec![],
        external_scanner_states: vec![],
        dynamic_prec_by_rule: vec![],
        rule_assoc_by_rule: vec![],
        alias_sequences: vec![],
        field_names: vec![],
        field_map: BTreeMap::new(),
        grammar: Grammar::default(),
        goto_indexing: GotoIndexing::NonterminalMap,
    }
}

// =========================================================================
// 1. Grammar-level alias_sequences tests
// =========================================================================

/// A freshly created Grammar has no alias sequences.
#[test]
fn grammar_new_has_empty_alias_sequences() {
    let grammar = Grammar::new("test".to_string());
    assert!(grammar.alias_sequences.is_empty());
    assert_eq!(grammar.max_alias_sequence_length, 0);
}

/// Default Grammar also has no alias sequences.
#[test]
fn grammar_default_has_empty_alias_sequences() {
    let grammar = Grammar::default();
    assert!(grammar.alias_sequences.is_empty());
    assert_eq!(grammar.max_alias_sequence_length, 0);
}

/// Inserting a single alias sequence is reflected correctly.
#[test]
fn grammar_single_alias_sequence() {
    let mut grammar = Grammar::new("test".to_string());
    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![Some("expr_alias".to_string())],
        },
    );
    grammar.max_alias_sequence_length = 1;

    assert_eq!(grammar.alias_sequences.len(), 1);
    let seq = &grammar.alias_sequences[&ProductionId(0)];
    assert_eq!(seq.aliases.len(), 1);
    assert_eq!(seq.aliases[0], Some("expr_alias".to_string()));
}

/// Multiple alias sequences with varying lengths.
#[test]
fn grammar_multiple_alias_sequences_varying_lengths() {
    let mut grammar = Grammar::new("test".to_string());

    // Production 0: length 2
    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![Some("a".to_string()), None],
        },
    );
    // Production 1: length 3
    grammar.alias_sequences.insert(
        ProductionId(1),
        AliasSequence {
            aliases: vec![None, Some("b".to_string()), Some("c".to_string())],
        },
    );
    grammar.max_alias_sequence_length = 3;

    assert_eq!(grammar.alias_sequences.len(), 2);
    assert_eq!(grammar.max_alias_sequence_length, 3);
    assert_eq!(grammar.alias_sequences[&ProductionId(0)].aliases.len(), 2);
    assert_eq!(grammar.alias_sequences[&ProductionId(1)].aliases.len(), 3);
}

/// All-None alias sequence (no aliases at any position).
#[test]
fn grammar_alias_sequence_all_none() {
    let mut grammar = Grammar::new("test".to_string());
    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![None, None, None],
        },
    );
    grammar.max_alias_sequence_length = 3;

    let seq = &grammar.alias_sequences[&ProductionId(0)];
    assert!(seq.aliases.iter().all(|a| a.is_none()));
}

/// All-Some alias sequence (alias at every position).
#[test]
fn grammar_alias_sequence_all_some() {
    let mut grammar = Grammar::new("test".to_string());
    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![
                Some("x".to_string()),
                Some("y".to_string()),
                Some("z".to_string()),
            ],
        },
    );
    grammar.max_alias_sequence_length = 3;

    let seq = &grammar.alias_sequences[&ProductionId(0)];
    assert!(seq.aliases.iter().all(|a| a.is_some()));
}

/// An empty alias sequence (length 0).
#[test]
fn grammar_alias_sequence_empty_vec() {
    let mut grammar = Grammar::new("test".to_string());
    grammar
        .alias_sequences
        .insert(ProductionId(0), AliasSequence { aliases: vec![] });
    // max_alias_sequence_length stays 0

    assert_eq!(grammar.alias_sequences[&ProductionId(0)].aliases.len(), 0);
    assert_eq!(grammar.max_alias_sequence_length, 0);
}

// =========================================================================
// 2. ParseTable-level alias_sequences tests
// =========================================================================

/// Default ParseTable has empty alias_sequences.
#[test]
fn parse_table_default_empty_alias_sequences() {
    let pt = ParseTable::default();
    assert!(pt.alias_sequences.is_empty());
}

/// ParseTable alias_sequences can hold Vec<Vec<Option<SymbolId>>>.
#[test]
fn parse_table_alias_sequences_populated() {
    let pt = ParseTable {
        alias_sequences: vec![
            vec![None, Some(SymbolId(5))],
            vec![Some(SymbolId(1)), None, Some(SymbolId(2))],
        ],
        ..ParseTable::default()
    };

    assert_eq!(pt.alias_sequences.len(), 2);
    assert_eq!(pt.alias_sequences[0].len(), 2);
    assert_eq!(pt.alias_sequences[1].len(), 3);
    assert_eq!(pt.alias_sequences[0][1], Some(SymbolId(5)));
    assert_eq!(pt.alias_sequences[1][0], Some(SymbolId(1)));
}

/// ParseTable alias_sequences with all None entries.
#[test]
fn parse_table_alias_sequences_all_none() {
    let pt = ParseTable {
        alias_sequences: vec![vec![None; 5]],
        ..ParseTable::default()
    };

    assert_eq!(pt.alias_sequences.len(), 1);
    assert!(pt.alias_sequences[0].iter().all(|a| a.is_none()));
}

/// ParseTable with many alias sequences (stress test).
#[test]
fn parse_table_many_alias_sequences() {
    let mut pt = ParseTable::default();
    let count = 100;
    for i in 0..count {
        let seq: Vec<Option<SymbolId>> = (0..=(i % 10))
            .map(|j| {
                if j % 2 == 0 {
                    Some(SymbolId(j as u16))
                } else {
                    None
                }
            })
            .collect();
        pt.alias_sequences.push(seq);
    }

    assert_eq!(pt.alias_sequences.len(), count);
    // The longest sequence should have 10+1 = 11 elements (when i%10 == 10, but
    // i%10 maxes at 9 so 10 elements).
    let max_len = pt.alias_sequences.iter().map(|s| s.len()).max().unwrap();
    assert_eq!(max_len, 10);
}

/// make_empty_table produces empty alias_sequences.
#[test]
fn make_empty_table_has_no_alias_sequences() {
    let pt = make_empty_table(2, 3, 1, 0);
    assert!(pt.alias_sequences.is_empty());
}

// =========================================================================
// 3. LanguageBuilder alias defaults
// =========================================================================

/// LanguageBuilder generates alias_count=0 for a grammar without aliases.
#[test]
fn language_builder_alias_count_zero() {
    let grammar = GrammarBuilder::new("test_alias")
        .token("x", "x")
        .rule("start", vec!["x"])
        .start("start")
        .build();

    let table = ParseTable::default();
    let builder = LanguageBuilder::new(grammar, table);
    let lang = builder
        .generate_language()
        .expect("generate_language failed");

    assert_eq!(lang.alias_count, 0);
    assert_eq!(lang.max_alias_sequence_length, 0);
}

/// LanguageBuilder sets alias_map and alias_sequences to null.
#[test]
fn language_builder_alias_pointers_null() {
    let grammar = GrammarBuilder::new("test_ptr")
        .token("a", "a")
        .rule("root", vec!["a"])
        .start("root")
        .build();

    let table = ParseTable::default();
    let builder = LanguageBuilder::new(grammar, table);
    let lang = builder
        .generate_language()
        .expect("generate_language failed");

    assert!(lang.alias_map.is_null());
    assert!(lang.alias_sequences.is_null());
}

/// Alias ABI data is emitted when alias counters are nonzero.
#[test]
fn alias_abi_emits_non_null_pointers_when_counters_nonzero() {
    let mut grammar = GrammarBuilder::new("alias_ptr")
        .token("x", "x")
        .rule("start", vec!["x"])
        .start("start")
        .build();

    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![Some("x".to_string())],
        },
    );
    grammar.max_alias_sequence_length = 1;

    // The synthetic fixture puts EOF at the actual grammar's start symbol.
    // Build the grammar's own table so both native writers see the same IDs.
    let sets = adze_glr_core::FirstFollowSets::compute(&grammar).expect("FIRST/FOLLOW");
    let table = adze_glr_core::build_lr1_automaton(&grammar, &sets).expect("LR(1) table");
    assert_ne!(table.start_symbol, table.eof_symbol);
    assert_eq!(direct_alias_column(&grammar, &table), 1);

    let generated = AbiLanguageBuilder::new(&grammar, &table)
        .generate()
        .to_string();
    assert!(generated.contains("static ALIAS_MAP"));
    assert!(generated.contains("static ALIAS_SEQUENCES"));
    assert!(generated.contains("alias_map : ALIAS_MAP . as_ptr ()"));
    assert!(generated.contains("alias_sequences : ALIAS_SEQUENCES . as_ptr ()"));
}

fn direct_alias_column(grammar: &Grammar, table: &ParseTable) -> u16 {
    let builder = LanguageBuilder::new(grammar.clone(), table.clone());
    let lang = builder
        .generate_language()
        .expect("generate_language failed");

    assert_eq!(lang.production_id_count, 1);
    assert_eq!(lang.alias_count, 1);
    assert_eq!(lang.max_alias_sequence_length, 1);
    assert!(!lang.alias_map.is_null());
    assert!(!lang.alias_sequences.is_null());

    // SAFETY: generate_language leaked these arrays for the returned language.
    let alias_map = unsafe { std::slice::from_raw_parts(lang.alias_map, 1) };
    // SAFETY: production_id_count * max_alias_sequence_length == 1 here.
    let alias_sequences = unsafe { std::slice::from_raw_parts(lang.alias_sequences, 1) };
    assert_eq!(alias_map, &[0]);
    alias_sequences[0]
}

fn external_alias_inputs() -> (Grammar, ParseTable) {
    let mut grammar = GrammarBuilder::new("external_alias")
        .token("t", "t")
        .rule("root", vec!["t"])
        .start("root")
        .build();
    grammar.externals.push(adze_ir::ExternalToken {
        name: "INDENT".into(),
        symbol_id: SymbolId(200),
    });
    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![Some("INDENT".into())],
        },
    );
    grammar.validate().expect("valid external alias");
    let sets = adze_glr_core::FirstFollowSets::compute(&grammar).expect("FIRST/FOLLOW");
    let table = adze_glr_core::build_lr1_automaton(&grammar, &sets).expect("LR(1)");
    // EOF, internal t, external INDENT, nonterminal root.
    assert_eq!(table.symbol_to_index[&SymbolId(200)], 2);
    (grammar, table)
}

#[test]
fn test_external_alias_codegen_uses_declared_external_column() {
    let (grammar, table) = external_alias_inputs();
    let code = AbiLanguageBuilder::new(&grammar, &table)
        .try_generate()
        .expect("external alias")
        .to_string();
    assert!(code.contains("EXTERNAL_SCANNER_SYMBOL_MAP : & [u16] = & [2u16]"));
    assert!(code.contains("ALIAS_SEQUENCES : & [u16] = & [2u16]"));
}

#[test]
fn test_external_alias_direct_uses_declared_external_column() {
    let (grammar, table) = external_alias_inputs();
    assert_eq!(direct_alias_column(&grammar, &table), 2);
}

#[test]
fn test_external_alias_refuses_missing_column_in_both_builders() {
    let (grammar, mut table) = external_alias_inputs();
    table.symbol_to_index.remove(&SymbolId(200));
    let generated =
        invalid_table(AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module());
    let direct = invalid_table(LanguageBuilder::new(grammar, table).generate_language());
    assert_eq!(generated, direct);
    assert_eq!(
        generated,
        "grammar 'external_alias' alias 'INDENT' resolves to symbol 200 which has no column in the parse-table symbol index: regenerate the table from the same grammar"
    );
}

#[test]
fn test_external_alias_refuses_oversized_column_in_both_builders() {
    let (grammar, mut table) = external_alias_inputs();
    table.symbol_to_index.insert(SymbolId(200), 65_536);
    let generated =
        invalid_table(AbiLanguageBuilder::new(&grammar, &table).try_generate_for_module());
    let direct = invalid_table(LanguageBuilder::new(grammar, table).generate_language());
    assert_eq!(generated, direct);
    assert_eq!(
        generated,
        "grammar 'external_alias' alias 'INDENT' resolved to symbol 200, whose table column 65536 exceeds the generated ABI symbol domain"
    );
}

fn assert_alias_column_refused(grammar: &Grammar, table: &ParseTable, reason: &str) {
    let generated = AbiLanguageBuilder::new(grammar, table).try_generate_for_module();
    let direct = LanguageBuilder::new(grammar.clone(), table.clone()).generate_language();
    assert!(
        generated.is_err() && direct.is_err(),
        "{reason}: generated ok={}, direct ok={}",
        generated.is_ok(),
        direct.is_ok()
    );
    let generated = invalid_table(generated);
    assert_eq!(generated, invalid_table(direct));
    let name = grammar.alias_sequences[&ProductionId(0)].aliases[0]
        .as_deref()
        .expect("named alias");
    assert!(
        generated.contains(&format!("alias '{name}'")),
        "{generated}"
    );
    assert!(generated.contains(reason), "{generated}");
}

#[test]
fn alias_column_rejects_zero_even_with_matching_reverse_entry() {
    let (grammar, mut table) = external_alias_inputs();
    let eof = table.index_to_symbol[0];
    table.symbol_to_index.insert(SymbolId(200), 0);
    table.symbol_to_index.insert(eof, 2);
    table.index_to_symbol.swap(0, 2);
    assert_alias_column_refused(&grammar, &table, "column 0 is reserved");
}

#[test]
fn alias_column_must_fit_the_table_and_the_abi() {
    let (grammar, mut table) = external_alias_inputs();
    for column in [table.symbol_count, 65_535] {
        table.symbol_to_index.insert(SymbolId(200), column);
        assert_alias_column_refused(&grammar, &table, &format!("column {column} is outside"));
    }
}

#[test]
fn alias_column_must_belong_to_the_declared_symbol() {
    let (mut grammar, mut table) = external_alias_inputs();
    for (name, column) in [("t", 1), ("INDENT", 2), ("root", 3)] {
        grammar.alias_sequences[&ProductionId(0)].aliases[0] = Some(name.into());
        let expected = table.index_to_symbol[column];
        table.index_to_symbol[column] = SymbolId(42);
        assert_alias_column_refused(
            &grammar,
            &table,
            &format!("column {column} belongs to symbol 42"),
        );
        table.index_to_symbol[column] = expected;
    }
}

#[test]
fn alias_column_rejects_a_missing_reverse_entry_for_a_sparse_symbol() {
    let (grammar, mut table) = external_alias_inputs();
    for len in [2, 0] {
        table.index_to_symbol.truncate(len);
        assert_alias_column_refused(&grammar, &table, "column 2 has no reverse");
    }
}

#[test]
fn alias_column_rejects_shared_ownership_even_if_one_direction_matches() {
    let (grammar, mut table) = external_alias_inputs();
    table.symbol_to_index.insert(SymbolId(200), 1);
    assert_alias_column_refused(&grammar, &table, "column 1");
    table.symbol_to_index.insert(SymbolId(200), 2);
    table.symbol_to_index.insert(SymbolId(201), 2);
    assert_alias_column_refused(&grammar, &table, "column 2 is shared");
}

#[test]
fn alias_column_allows_identity_tables_without_a_reverse_map() {
    let (mut grammar, mut table) = external_alias_inputs();
    grammar.alias_sequences[&ProductionId(0)].aliases[0] = Some("t".into());
    assert_eq!(table.index_to_symbol[1], SymbolId(1));
    table.index_to_symbol.clear();
    assert_eq!(direct_alias_column(&grammar, &table), 1);
    let code = AbiLanguageBuilder::new(&grammar, &table)
        .try_generate_for_module()
        .expect("identity column")
        .to_string();
    assert!(code.contains("ALIAS_SEQUENCES : & [u16] = & [1u16]"));
}

#[test]
fn test_external_alias_unknown_name_still_uses_zero_cell() {
    let (mut grammar, table) = external_alias_inputs();
    grammar.alias_sequences[&ProductionId(0)].aliases[0] = Some("UNKNOWN".into());
    assert_eq!(direct_alias_column(&grammar, &table), 0);
    let code = AbiLanguageBuilder::new(&grammar, &table)
        .try_generate()
        .expect("unresolved alias")
        .to_string();
    assert!(code.contains("ALIAS_SEQUENCES : & [u16] = & [0u16]"));
}

/// LanguageBuilder preserves alias_count=0 with multiple tokens.
#[test]
fn language_builder_many_tokens_alias_zero() {
    let grammar = GrammarBuilder::new("multi")
        .token("a", "a")
        .token("b", "b")
        .token("c", "c")
        .rule("start", vec!["a", "b", "c"])
        .start("start")
        .build();

    let table = ParseTable::default();
    let builder = LanguageBuilder::new(grammar, table);
    let lang = builder
        .generate_language()
        .expect("generate_language failed");

    assert_eq!(lang.alias_count, 0);
    assert_eq!(lang.max_alias_sequence_length, 0);
}

/// LanguageBuilder derives alias counters from grammar alias sequences.
#[test]
fn language_builder_uses_grammar_alias_sequences_for_alias_counters() {
    let mut grammar = GrammarBuilder::new("alias_test")
        .token("x", "x")
        .rule("start", vec!["x"])
        .start("start")
        .build();

    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![Some("alias_x".to_string())],
        },
    );
    grammar.max_alias_sequence_length = 1;

    let table = ParseTable::default();
    let builder = LanguageBuilder::new(grammar, table);
    let lang = builder
        .generate_language()
        .expect("generate_language failed");

    // production_id_count reflects alias_sequences.len()
    assert_eq!(lang.production_id_count, 1);
    assert_eq!(lang.alias_count, 1);
    assert_eq!(lang.max_alias_sequence_length, 1);
}

/// LanguageBuilder deduplicates repeated alias names across productions.
#[test]
fn language_builder_deduplicates_alias_names() {
    let mut grammar = GrammarBuilder::new("alias_dupe")
        .token("x", "x")
        .token("y", "y")
        .rule("start", vec!["x"])
        .start("start")
        .build();

    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![
                Some("same_alias".to_string()),
                Some("same_alias".to_string()),
            ],
        },
    );
    grammar.alias_sequences.insert(
        ProductionId(1),
        AliasSequence {
            aliases: vec![
                Some("same_alias".to_string()),
                None,
                Some("other_alias".to_string()),
            ],
        },
    );
    grammar.max_alias_sequence_length = 3;

    let table = ParseTable::default();
    let builder = LanguageBuilder::new(grammar, table);
    let lang = builder
        .generate_language()
        .expect("generate_language failed");

    assert_eq!(lang.alias_count, 2);
    assert_eq!(lang.max_alias_sequence_length, 3);
}

// =========================================================================
// 4. Serializer alias defaults
// =========================================================================

/// Serialized language has alias_count = 0 for default grammar.
#[test]
fn serializer_alias_count_zero() {
    let grammar = GrammarBuilder::new("ser_test")
        .token("t", "t")
        .rule("start", vec!["t"])
        .start("start")
        .build();
    let table = ParseTable::default();

    let json = serialize_language(&grammar, &table, None).expect("serialization failed");
    let lang: SerializableLanguage = serde_json::from_str(&json).unwrap();

    assert_eq!(lang.alias_count, 0);
}

/// Serialized language roundtrips correctly with zero alias_count.
#[test]
fn serializer_alias_count_roundtrip() {
    let grammar = GrammarBuilder::new("roundtrip")
        .token("num", r"\d+")
        .rule("expr", vec!["num"])
        .start("expr")
        .build();
    let table = ParseTable::default();

    let json = serialize_language(&grammar, &table, None).expect("serialization failed");
    let lang1: SerializableLanguage = serde_json::from_str(&json).unwrap();

    // Re-serialize and compare
    let json2 = serde_json::to_string_pretty(&lang1).unwrap();
    let lang2: SerializableLanguage = serde_json::from_str(&json2).unwrap();

    assert_eq!(lang1, lang2);
    assert_eq!(lang1.alias_count, 0);
}

// =========================================================================
// 5. AliasSequence struct tests
// =========================================================================

/// AliasSequence can be constructed with mixed Some/None values.
#[test]
fn alias_sequence_mixed_values() {
    let seq = AliasSequence {
        aliases: vec![
            Some("first".to_string()),
            None,
            Some("third".to_string()),
            None,
            None,
        ],
    };
    assert_eq!(seq.aliases.len(), 5);
    assert_eq!(seq.aliases[0].as_deref(), Some("first"));
    assert_eq!(seq.aliases[1], None);
    assert_eq!(seq.aliases[2].as_deref(), Some("third"));
}

/// AliasSequence can be cloned and equality holds on aliases.
#[test]
fn alias_sequence_clone() {
    let seq = AliasSequence {
        aliases: vec![Some("a".to_string()), None],
    };
    let cloned = seq.clone();
    assert_eq!(cloned.aliases.len(), seq.aliases.len());
    for i in 0..seq.aliases.len() {
        assert_eq!(seq.aliases[i], cloned.aliases[i]);
    }
}

/// AliasSequence debug output is non-empty.
#[test]
fn alias_sequence_debug() {
    let seq = AliasSequence {
        aliases: vec![Some("debug_test".to_string())],
    };
    let debug = format!("{:?}", seq);
    assert!(debug.contains("debug_test"));
}

/// AliasSequence serializes to JSON and deserializes back.
#[test]
fn alias_sequence_serde_roundtrip() {
    let seq = AliasSequence {
        aliases: vec![Some("alpha".to_string()), None, Some("beta".to_string())],
    };
    let json = serde_json::to_string(&seq).expect("serialize failed");
    let deserialized: AliasSequence = serde_json::from_str(&json).expect("deserialize failed");

    assert_eq!(deserialized.aliases.len(), 3);
    assert_eq!(deserialized.aliases[0], Some("alpha".to_string()));
    assert_eq!(deserialized.aliases[1], None);
    assert_eq!(deserialized.aliases[2], Some("beta".to_string()));
}

// =========================================================================
// 6. Grammar with alias_sequences and max_alias_sequence_length coherence
// =========================================================================

/// max_alias_sequence_length should match the longest alias sequence.
#[test]
fn grammar_max_alias_length_matches_longest() {
    let mut grammar = Grammar::new("test".to_string());
    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![Some("a".to_string())],
        },
    );
    grammar.alias_sequences.insert(
        ProductionId(1),
        AliasSequence {
            aliases: vec![None, None, None, Some("d".to_string())],
        },
    );

    let actual_max = grammar
        .alias_sequences
        .values()
        .map(|s| s.aliases.len())
        .max()
        .unwrap_or(0);

    assert_eq!(actual_max, 4);
    // If we set max_alias_sequence_length properly:
    grammar.max_alias_sequence_length = actual_max;
    assert_eq!(grammar.max_alias_sequence_length, 4);
}

/// ProductionId ordering is preserved in alias_sequences IndexMap.
#[test]
fn grammar_alias_sequences_preserve_insertion_order() {
    let mut grammar = Grammar::new("order".to_string());
    let ids = [
        ProductionId(5),
        ProductionId(2),
        ProductionId(9),
        ProductionId(0),
    ];

    for &pid in &ids {
        grammar.alias_sequences.insert(
            pid,
            AliasSequence {
                aliases: vec![Some(format!("alias_{}", pid.0))],
            },
        );
    }

    let keys: Vec<ProductionId> = grammar.alias_sequences.keys().copied().collect();
    assert_eq!(keys, ids);
}

// =========================================================================
// 7. GrammarBuilder builds with empty aliases
// =========================================================================

/// GrammarBuilder::build() always produces empty alias_sequences.
#[test]
fn grammar_builder_produces_empty_aliases() {
    let grammar = GrammarBuilder::new("builder_test")
        .token("a", "a")
        .token("b", "b")
        .rule("start", vec!["a"])
        .rule("start", vec!["b"])
        .start("start")
        .build();

    assert!(grammar.alias_sequences.is_empty());
    assert_eq!(grammar.max_alias_sequence_length, 0);
}

/// GrammarBuilder with externals also produces empty alias_sequences.
#[test]
fn grammar_builder_with_externals_empty_aliases() {
    let grammar = GrammarBuilder::new("ext_test")
        .token("x", "x")
        .external("INDENT")
        .rule("start", vec!["x"])
        .start("start")
        .build();

    assert!(grammar.alias_sequences.is_empty());
    assert_eq!(grammar.max_alias_sequence_length, 0);
}

// =========================================================================
// 8. Grammar with alias_sequences does not break serialization
// =========================================================================

/// A grammar with populated alias_sequences can still be serialized.
#[test]
fn serializer_grammar_with_aliases_does_not_panic() {
    let mut grammar = GrammarBuilder::new("alias_ser")
        .token("t", "t")
        .rule("s", vec!["t"])
        .start("s")
        .build();

    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![Some("aliased_t".to_string())],
        },
    );
    grammar.max_alias_sequence_length = 1;

    let table = ParseTable::default();
    let json = serialize_language(&grammar, &table, None);
    assert!(json.is_ok(), "serialization should not fail");
}

/// Serialized alias_count remains 0 even when grammar has alias_sequences
/// (serializer does not yet use alias_sequences to compute alias_count).
#[test]
fn serializer_alias_count_still_zero_with_grammar_aliases() {
    let mut grammar = GrammarBuilder::new("alias_ser2")
        .token("t", "t")
        .rule("s", vec!["t"])
        .start("s")
        .build();

    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![Some("my_alias".to_string())],
        },
    );

    let table = ParseTable::default();
    let json = serialize_language(&grammar, &table, None).unwrap();
    let lang: SerializableLanguage = serde_json::from_str(&json).unwrap();
    assert_eq!(lang.alias_count, 0);
}

// =========================================================================
// 9. Large / edge-case alias sequences
// =========================================================================

/// A single alias sequence with many positions.
#[test]
fn grammar_large_alias_sequence() {
    let mut grammar = Grammar::new("large".to_string());
    let len = 256;
    let aliases: Vec<Option<String>> = (0..len)
        .map(|i| {
            if i % 3 == 0 {
                Some(format!("alias_{i}"))
            } else {
                None
            }
        })
        .collect();

    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: aliases.clone(),
        },
    );
    grammar.max_alias_sequence_length = len;

    assert_eq!(grammar.alias_sequences[&ProductionId(0)].aliases.len(), len);
    // Verify sampling
    assert_eq!(
        grammar.alias_sequences[&ProductionId(0)].aliases[0],
        Some("alias_0".to_string())
    );
    assert_eq!(grammar.alias_sequences[&ProductionId(0)].aliases[1], None);
    assert_eq!(grammar.alias_sequences[&ProductionId(0)].aliases[2], None);
    assert_eq!(
        grammar.alias_sequences[&ProductionId(0)].aliases[3],
        Some("alias_3".to_string())
    );
}

/// Unicode alias names are supported.
#[test]
fn alias_sequence_unicode_names() {
    let seq = AliasSequence {
        aliases: vec![
            Some("日本語".to_string()),
            Some("émoji🎉".to_string()),
            None,
            Some("Ñoño".to_string()),
        ],
    };

    assert_eq!(seq.aliases[0].as_deref(), Some("日本語"));
    assert_eq!(seq.aliases[1].as_deref(), Some("émoji🎉"));
    assert_eq!(seq.aliases[3].as_deref(), Some("Ñoño"));
}

// =========================================================================
// 10. ABI struct defaults (via validation module)
// =========================================================================

/// The LanguageBuilder ABI output has version 15 and correct alias defaults.
#[test]
fn abi_language_version_and_alias_defaults() {
    let grammar = GrammarBuilder::new("abi_test")
        .token("id", "id")
        .rule("root", vec!["id"])
        .start("root")
        .build();

    let table = ParseTable::default();
    let builder = LanguageBuilder::new(grammar, table);
    let lang = builder
        .generate_language()
        .expect("generate_language failed");

    assert_eq!(lang.version, 15);
    assert_eq!(lang.alias_count, 0);
    assert_eq!(lang.max_alias_sequence_length, 0);
    assert!(lang.alias_map.is_null());
    assert!(lang.alias_sequences.is_null());
}

/// set_start_can_be_empty does not affect alias defaults.
#[test]
fn language_builder_start_empty_alias_unaffected() {
    let grammar = GrammarBuilder::new("nullable")
        .token("x", "x")
        .rule("start", vec!["x"])
        .start("start")
        .build();

    let table = ParseTable::default();
    let mut builder = LanguageBuilder::new(grammar, table);
    builder.set_start_can_be_empty(true);

    let lang = builder
        .generate_language()
        .expect("generate_language failed");

    assert_eq!(lang.alias_count, 0);
    assert_eq!(lang.max_alias_sequence_length, 0);
    assert!(lang.alias_map.is_null());
    assert!(lang.alias_sequences.is_null());
}

// #1492: Exercise raw alias metadata separately from the u8 syntax RHS limit.
// A sparse production ID gives the second row a nonzero, observable start.
fn alias_rows(production: u16, width: usize) -> Grammar {
    let mut grammar = Grammar::new("alias_width".into());
    let production_id = ProductionId(production);
    let lhs = SymbolId(3);
    grammar.rule_names.insert(lhs, "root".into());
    grammar.add_rule(adze_ir::Rule {
        lhs,
        rhs: vec![],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id,
    });
    let mut aliases = vec![None; width];
    if let Some(last) = aliases.last_mut() {
        *last = Some("root".into());
    }
    grammar
        .alias_sequences
        .insert(production_id, AliasSequence { aliases });
    grammar
}

fn invalid_table<T>(result: adze_tablegen::Result<T>) -> String {
    match result {
        Err(adze_tablegen::TableGenError::InvalidTable(message)) => message,
        Err(other) => panic!("expected InvalidTable, got {other}"),
        Ok(_) => panic!("generated a language with unrepresentable alias metadata"),
    }
}

const STRIDE_REFUSAL: &str = "grammar 'alias_width' production 1 has alias sequence length 65536, which exceeds the generated ABI alias-map stride domain (maximum 65535)";

#[test]
fn abi_builder_refuses_oversized_alias_stride() {
    let grammar = alias_rows(1, 65_536);
    let table = make_empty_table(1, 1, 1, 0);
    let builder = AbiLanguageBuilder::new(&grammar, &table);
    assert_eq!(invalid_table(builder.try_generate()), STRIDE_REFUSAL);
}

#[test]
fn language_builder_refuses_oversized_alias_stride() {
    let grammar = alias_rows(1, 65_536);
    let table = make_empty_table(1, 1, 1, 0);
    let builder = LanguageBuilder::new(grammar, table);
    assert_eq!(invalid_table(builder.generate_language()), STRIDE_REFUSAL);
}

fn assert_both_refuse(grammar: Grammar, expected: &str) {
    let table = make_empty_table(1, 1, 1, 0);
    let abi = AbiLanguageBuilder::new(&grammar, &table);
    let generated = invalid_table(abi.try_generate_for_module());
    let direct = invalid_table(LanguageBuilder::new(grammar, table).generate_language());
    assert_eq!(generated, direct);
    assert_eq!(generated, expected);
}

#[test]
fn alias_stride_reports_production_even_when_declared_width_matches() {
    let mut grammar = alias_rows(1, 65_536);
    grammar.max_alias_sequence_length = 65_536;
    // Empty cells still occupy positions, even with no alias names.
    grammar.alias_sequences[&ProductionId(1)].aliases.fill(None);
    assert_both_refuse(grammar, STRIDE_REFUSAL);
}

#[test]
fn alias_stride_checks_sequences_beyond_the_last_rule_slot() {
    let mut grammar = alias_rows(1, 65_536);
    grammar.rules[&SymbolId(3)][0].production_id = ProductionId(0);
    grammar.max_alias_sequence_length = 1;
    grammar.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![None],
        },
    );
    assert_both_refuse(grammar, STRIDE_REFUSAL);
}

#[test]
fn alias_stride_reports_oversized_declared_width_without_sequences() {
    let mut grammar = Grammar::new("alias_width".into());
    grammar.max_alias_sequence_length = 65_536;
    assert_both_refuse(
        grammar,
        "grammar 'alias_width' declares max_alias_sequence_length 65536, which exceeds the generated ABI alias-map stride domain (maximum 65535)",
    );
}

#[test]
fn alias_stride_refusal_precedes_narrower_syntax_limit() {
    let mut grammar = alias_rows(1, 65_536);
    grammar.tokens.insert(
        SymbolId(1),
        adze_ir::Token {
            name: "x".into(),
            pattern: adze_ir::TokenPattern::String("x".into()),
            fragile: false,
        },
    );
    grammar.rules[&SymbolId(3)][0].rhs = vec![adze_ir::Symbol::Terminal(SymbolId(1)); 65_536];
    grammar
        .validate()
        .expect("the IR permits this wide production");
    assert_both_refuse(grammar, STRIDE_REFUSAL);
}

#[test]
fn alias_stride_rejects_first_unrepresentable_offset() {
    let mut grammar = alias_rows(5, 32_768);
    let first = AliasSequence {
        aliases: vec![Some("root".into())],
    };
    grammar.alias_sequences.insert(ProductionId(2), first);
    assert_both_refuse(
        grammar,
        "grammar 'alias_width' production 5 has alias-map offset 65536, which exceeds the generated ABI alias-map offset domain (maximum 65535)",
    );
}

#[test]
fn equal_alias_rows_share_a_start_where_they_would_not_fit() -> adze_tablegen::Result<()> {
    let grammar = alias_rows(5, 32_768);
    let table = make_empty_table(1, 1, 1, 0);
    let code = AbiLanguageBuilder::new(&grammar, &table)
        .try_generate()?
        .to_string();
    assert!(code.contains("ALIAS_MAP : & [u16] = & [0u16 , 0u16 , 0u16 , 0u16 , 0u16 , 32768u16]"));
    Ok(())
}

#[test]
fn alias_stride_accepts_maximum_width_and_last_row_start() -> adze_tablegen::Result<()> {
    let grammar = alias_rows(1, 65_535);
    let table = make_empty_table(1, 1, 1, 0);
    let code = AbiLanguageBuilder::new(&grammar, &table)
        .try_generate()?
        .to_string();
    assert!(code.contains("max_alias_sequence_length : 65535u16"));
    assert!(code.contains("ALIAS_MAP : & [u16] = & [0u16 , 65535u16]"));
    let (_, start) = code
        .split_once("static ALIAS_SEQUENCES : & [u16] = & [")
        .expect("alias data");
    let (cells, _) = start.split_once(']').expect("alias data end");
    let expected = std::iter::repeat_n("0u16", 131_069).chain(["3u16"]);
    assert!(cells.split(',').map(str::trim).eq(expected));

    let language = LanguageBuilder::new(grammar, table).generate_language()?;
    assert_eq!(language.production_id_count, 2);
    assert_eq!(language.max_alias_sequence_length, 65_535);
    assert_eq!(language.alias_count, 1);
    assert!(!language.alias_map.is_null());
    assert!(!language.alias_sequences.is_null());
    // SAFETY: generate_language leaks the dense arrays for this language.
    // The checked dimensions above give two starts and 2 * 65,535 cells.
    let (map, cells) = unsafe {
        (
            std::slice::from_raw_parts(language.alias_map, 2),
            std::slice::from_raw_parts(language.alias_sequences, 131_070),
        )
    };
    assert_eq!(map, [0, 65_535]);
    assert!(cells[..131_069].iter().all(|&cell| cell == 0));
    assert_eq!(cells[131_069], 3);
    Ok(())
}

#[test]
fn alias_stride_zero_keeps_empty_sequences_absent() -> adze_tablegen::Result<()> {
    let grammar = alias_rows(1, 0);
    let table = make_empty_table(1, 1, 1, 0);
    let code = AbiLanguageBuilder::new(&grammar, &table)
        .try_generate()?
        .to_string();
    assert!(code.contains("max_alias_sequence_length : 0u16"));
    assert!(!code.contains("static ALIAS_"));
    let language = LanguageBuilder::new(grammar, table).generate_language()?;
    assert_eq!(language.max_alias_sequence_length, 0);
    assert!(language.alias_map.is_null());
    assert!(language.alias_sequences.is_null());
    Ok(())
}

#[test]
fn alias_stride_pads_to_declared_width_with_distinct_slot_counts() -> adze_tablegen::Result<()> {
    let mut grammar = alias_rows(0, 1);
    grammar.max_alias_sequence_length = 3;
    let mut unaliased = grammar.rules[&SymbolId(3)][0].clone();
    unaliased.production_id = ProductionId(2);
    grammar.add_rule(unaliased);
    let table = make_empty_table(1, 1, 1, 0);

    // Static generation covers every production slot, including the gap.
    let code = AbiLanguageBuilder::new(&grammar, &table)
        .try_generate()?
        .to_string();
    assert!(code.contains("max_alias_sequence_length : 3u16"));
    assert!(code.contains("ALIAS_MAP : & [u16] = & [0u16 , 3u16 , 6u16]"));
    assert!(code.contains("ALIAS_SEQUENCES : & [u16] = & [3u16 , 0u16 , 0u16 , 0u16 , 0u16 , 0u16 , 0u16 , 0u16 , 0u16]"));

    // The direct builder stops at the last alias-bearing production.
    let language = LanguageBuilder::new(grammar, table).generate_language()?;
    assert_eq!(language.production_id_count, 1);
    assert_eq!(language.max_alias_sequence_length, 3);
    Ok(())
}
