//! #930: streaming Forest → selected AdzeDocument materializer proof.
//!
//! These adapter tests cover constructed forests and driver reductions.
//! The generated consumer separately exercises production lexer commitment.

#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::__private::align_true_glr_parse_table_to_language_symbols;
use adze::decoder::{decode_grammar, decode_parse_table};
use adze::glr_parser::{AlternativeSummary, AmbiguitySummary, SelectionReason};
use adze::glr_streaming_runtime::{
    materialize_streaming_forest, materialize_streaming_forest_document,
};
use adze::pure_parser::{ExternalScanner, TSLanguage, TSLexState, TSParseAction, TSRule};
use adze_glr_core::parse_forest::{ERROR_SYMBOL, ErrorMeta, ForestAlternative};
use adze_glr_core::{Forest, ForestNode, ParseForest, ParseTable};
use adze_ir::builder::GrammarBuilder;
use adze_ir::{Grammar, StateId, SymbolId};
use std::collections::HashMap;
use std::ptr;

mod alias_field_fixture {
    use super::*;

    static SYMBOL_NAME_END: &[u8] = b"end\0";
    static SYMBOL_NAME_NUM: &[u8] = b"num\0";
    static SYMBOL_NAME_START: &[u8] = b"start\0";
    static FIELD_NAME_VALUE: &[u8] = b"value\0";

    #[repr(transparent)]
    struct SymbolNames([*const u8; 3]);
    unsafe impl Sync for SymbolNames {}

    static SYMBOL_NAMES: SymbolNames = SymbolNames([
        SYMBOL_NAME_END.as_ptr(),
        SYMBOL_NAME_NUM.as_ptr(),
        SYMBOL_NAME_START.as_ptr(),
    ]);

    #[repr(transparent)]
    struct FieldNames([*const u8; 1]);
    unsafe impl Sync for FieldNames {}

    static FIELD_NAMES: FieldNames = FieldNames([FIELD_NAME_VALUE.as_ptr()]);

    static SYMBOL_METADATA: [u8; 3] = [0x00, 0x03, 0x02];
    static SMALL_PARSE_TABLE: [u16; 8] = [1, 1, 2, 2, 0, 0x8001, 0, 0xFFFF];
    static SMALL_PARSE_TABLE_MAP: [u32; 4] = [0, 4, 6, 8];
    static LEX_MODES: [TSLexState; 3] = [
        TSLexState {
            lex_state: 0,
            external_lex_state: 0,
        },
        TSLexState {
            lex_state: 7,
            external_lex_state: 0,
        },
        TSLexState {
            lex_state: 3,
            external_lex_state: 0,
        },
    ];
    static PUBLIC_SYMBOL_MAP: [u16; 3] = [0, 5, 9];
    static PRIMARY_STATE_IDS: [u16; 3] = [0, 1, 2];
    static PRODUCTION_ID_MAP: [u16; 1] = [0];
    static PRODUCTION_LHS_INDEX: [u16; 1] = [2];
    static TS_RULES: [TSRule; 1] = [TSRule {
        lhs: 2,
        rhs_len: 1,
        _pad: 0,
    }];
    static ALIAS_MAP: [u16; 1] = [0];
    static ALIAS_SEQUENCES: [u16; 1] = [1];
    static FIELD_MAP_SLICES: [u16; 2] = [0, 1];
    static FIELD_MAP_ENTRIES: [u16; 2] = [0, 0];
    static PARSE_ACTIONS: [TSParseAction; 1] = [TSParseAction {
        action_type: 3,
        extra: 0,
        child_count: 1,
        dynamic_precedence: 0,
        symbol: 0,
    }];

    pub static LANGUAGE: TSLanguage = TSLanguage {
        version: 15,
        symbol_count: 3,
        alias_count: 1,
        token_count: 2,
        external_token_count: 0,
        state_count: 3,
        large_state_count: 0,
        production_id_count: 1,
        field_count: 1,
        max_alias_sequence_length: 1,
        production_id_map: PRODUCTION_ID_MAP.as_ptr(),
        parse_table: ptr::null(),
        small_parse_table: SMALL_PARSE_TABLE.as_ptr(),
        small_parse_table_map: SMALL_PARSE_TABLE_MAP.as_ptr(),
        parse_actions: PARSE_ACTIONS.as_ptr(),
        symbol_names: SYMBOL_NAMES.0.as_ptr(),
        field_names: FIELD_NAMES.0.as_ptr(),
        field_map_slices: FIELD_MAP_SLICES.as_ptr(),
        field_map_entries: FIELD_MAP_ENTRIES.as_ptr(),
        symbol_metadata: SYMBOL_METADATA.as_ptr(),
        public_symbol_map: PUBLIC_SYMBOL_MAP.as_ptr(),
        alias_map: ALIAS_MAP.as_ptr(),
        alias_sequences: ALIAS_SEQUENCES.as_ptr(),
        lex_modes: LEX_MODES.as_ptr() as *const _,
        lex_fn: None,
        keyword_lex_fn: None,
        keyword_capture_token: 0,
        external_scanner: ExternalScanner {
            states: ptr::null(),
            symbol_map: ptr::null(),
            create: None,
            destroy: None,
            scan: None,
            serialize: None,
            deserialize: None,
        },
        primary_state_ids: PRIMARY_STATE_IDS.as_ptr(),
        production_lhs_index: PRODUCTION_LHS_INDEX.as_ptr(),
        production_count: 1,
        eof_symbol: 0,
        rules: TS_RULES.as_ptr(),
        rule_count: 1,
    };
}

#[repr(transparent)]
struct SymbolNames([*const u8; 3]);
// SAFETY: pointers refer to static NUL-terminated byte literals.
unsafe impl Sync for SymbolNames {}

static SYMBOL_EOF: &[u8] = b"end\0";
static SYMBOL_A: &[u8] = b"a\0";
static SYMBOL_S: &[u8] = b"s\0";
static SYMBOL_NAMES: SymbolNames =
    SymbolNames([SYMBOL_EOF.as_ptr(), SYMBOL_A.as_ptr(), SYMBOL_S.as_ptr()]);
static LEX_MODES: [TSLexState; 1] = [TSLexState {
    lex_state: 0,
    external_lex_state: 0,
}];
static SYMBOL_METADATA: [u8; 3] = [0x01, 0x01, 0x03];

static TEST_LANGUAGE: TSLanguage = TSLanguage {
    version: 15,
    symbol_count: 3,
    alias_count: 0,
    token_count: 2,
    external_token_count: 0,
    state_count: 1,
    large_state_count: 0,
    production_id_count: 0,
    field_count: 0,
    max_alias_sequence_length: 0,
    eof_symbol: 0,
    rules: core::ptr::null(),
    rule_count: 0,
    production_count: 0,
    production_lhs_index: core::ptr::null(),
    production_id_map: core::ptr::null(),
    parse_table: core::ptr::null(),
    small_parse_table: core::ptr::null(),
    small_parse_table_map: core::ptr::null(),
    parse_actions: core::ptr::null(),
    symbol_names: SYMBOL_NAMES.0.as_ptr(),
    field_names: core::ptr::null(),
    field_map_slices: core::ptr::null(),
    field_map_entries: core::ptr::null(),
    symbol_metadata: SYMBOL_METADATA.as_ptr(),
    public_symbol_map: core::ptr::null(),
    alias_map: core::ptr::null(),
    alias_sequences: core::ptr::null(),
    lex_modes: LEX_MODES.as_ptr() as *const _,
    lex_fn: None,
    keyword_lex_fn: None,
    keyword_capture_token: 0,
    external_scanner: ExternalScanner {
        states: core::ptr::null(),
        symbol_map: core::ptr::null(),
        create: None,
        destroy: None,
        scan: None,
        serialize: None,
        deserialize: None,
    },
    primary_state_ids: core::ptr::null(),
};

fn aligned_parse_table(language: &'static TSLanguage) -> (Grammar, ParseTable) {
    let mut parse_table = decode_parse_table(language);
    align_true_glr_parse_table_to_language_symbols(language, &mut parse_table);
    let grammar = parse_table.grammar.clone();
    (grammar, parse_table)
}

fn tiny_grammar() -> Grammar {
    GrammarBuilder::new("streaming_forest_document")
        .token("a", "a")
        .rule("s", vec!["a"])
        .start("s")
        .build()
}

fn leaf(id: usize, symbol: SymbolId, span: (usize, usize)) -> ForestNode {
    ForestNode {
        id,
        symbol,
        span,
        alternatives: vec![ForestAlternative { children: vec![] }],
        error_meta: ErrorMeta::default(),
    }
}

fn symbol_by_name(parse_table: &ParseTable, name: &str) -> SymbolId {
    parse_table
        .symbol_metadata
        .iter()
        .find(|metadata| metadata.name == name)
        .map(|metadata| metadata.symbol_id)
        .unwrap_or_else(|| panic!("fixture should expose symbol '{name}'"))
}

/// Two complete roots with distinct structural keys so selection is forced.
fn constructed_ambiguous_forest(grammar: Grammar) -> Forest {
    ambiguous_with_recovery(grammar, ErrorMeta::default(), ErrorMeta::default())
}

fn ambiguous_with_recovery(grammar: Grammar, left: ErrorMeta, right: ErrorMeta) -> Forest {
    let start = grammar.start_symbol().expect("start symbol");
    let token_a = grammar.find_symbol_by_name("a").expect("token a");

    // Prefer the shorter/earlier structural key: root 0 wins over root 1.
    let root0 = ForestNode {
        id: 0,
        symbol: start,
        span: (0, 1),
        alternatives: vec![ForestAlternative { children: vec![2] }],
        error_meta: ErrorMeta::default(),
    };
    let root1 = ForestNode {
        id: 1,
        symbol: start,
        span: (0, 2),
        alternatives: vec![ForestAlternative { children: vec![3] }],
        error_meta: ErrorMeta::default(),
    };
    let mut child0 = leaf(2, token_a, (0, 1));
    let mut child1 = leaf(3, token_a, (0, 2));
    child0.error_meta = left;
    child1.error_meta = right;

    let mut nodes = HashMap::new();
    nodes.insert(0, root0.clone());
    nodes.insert(1, root1.clone());
    nodes.insert(2, child0);
    nodes.insert(3, child1);

    Forest::from_parse_forest_for_test(ParseForest {
        roots: vec![root0, root1],
        nodes,
        grammar,
        source: "aa".to_string(),
        next_node_id: 4,
    })
}

fn empty_parse_table(grammar: Grammar) -> ParseTable {
    let mut symbol_ids: Vec<SymbolId> = grammar.tokens.keys().copied().collect();
    symbol_ids.extend(grammar.rules.keys().copied());
    symbol_ids.sort_by_key(|id| id.0);
    symbol_ids.dedup();

    let symbol_count = symbol_ids.len().max(1);
    let mut symbol_to_index = std::collections::BTreeMap::new();
    for (index, id) in symbol_ids.iter().enumerate() {
        symbol_to_index.insert(*id, index);
    }

    ParseTable {
        action_table: vec![vec![vec![]; symbol_count]],
        goto_table: vec![vec![StateId(0); symbol_count]],
        state_count: 1,
        symbol_count,
        symbol_to_index,
        index_to_symbol: symbol_ids,
        token_count: grammar.tokens.len(),
        external_token_count: 0,
        start_symbol: grammar.start_symbol().unwrap_or(SymbolId(0)),
        grammar,
        rules: Vec::new(),
        dynamic_prec_by_rule: Vec::new(),
        ..ParseTable::default()
    }
}

fn constructed_fielded_pair_forest(source: &str) -> (Forest, Grammar, ParseTable) {
    let language = adze_example::fielded_typed_cst_contract::grammar::language();
    let grammar = decode_grammar(language);
    let parse_table = decode_parse_table(language);
    let reference = adze_example::fielded_typed_cst_contract::grammar::parse_document(source)
        .expect("reference parse_document should succeed for fielded pair fixture");

    let pair = find_node_by_kind(reference.tree().root(), "Pair")
        .expect("reference document should expose Pair node");
    let left = pair
        .edge_by_field_name("left")
        .and_then(|edge| edge.child())
        .expect("reference Pair should expose left field");
    let right = pair
        .edge_by_field_name("right")
        .and_then(|edge| edge.child())
        .expect("reference Pair should expose right field");

    let source_root_sym = reference.tree().root().grammar_id();
    let pair_sym = pair.grammar_id();
    let left_sym = left.grammar_id();
    let right_sym = right.grammar_id();

    let source_root = ForestNode {
        id: 0,
        symbol: source_root_sym,
        span: (0, source.len()),
        alternatives: vec![ForestAlternative { children: vec![1] }],
        error_meta: ErrorMeta::default(),
    };
    let pair_node = ForestNode {
        id: 1,
        symbol: pair_sym,
        span: (0, source.len()),
        alternatives: vec![ForestAlternative {
            children: vec![2, 3],
        }],
        error_meta: ErrorMeta::default(),
    };
    let left_child = leaf(
        2,
        left_sym,
        (left.byte_range().start, left.byte_range().end),
    );
    let right_child = leaf(
        3,
        right_sym,
        (right.byte_range().start, right.byte_range().end),
    );

    let mut nodes = HashMap::new();
    nodes.insert(0, source_root.clone());
    nodes.insert(1, pair_node);
    nodes.insert(2, left_child);
    nodes.insert(3, right_child);

    let forest = Forest::from_parse_forest_for_test(ParseForest {
        roots: vec![source_root],
        nodes,
        grammar: grammar.clone(),
        source: source.to_string(),
        next_node_id: 4,
    });

    (forest, grammar, parse_table)
}

fn constructed_alias_field_forest(source: &str) -> (Forest, Grammar, ParseTable) {
    let language = &alias_field_fixture::LANGUAGE;
    let (grammar, parse_table) = aligned_parse_table(language);

    let start = parse_table.rules[0].lhs;
    let num = symbol_by_name(&parse_table, "num");
    let root = ForestNode {
        id: 0,
        symbol: start,
        span: (0, source.len()),
        alternatives: vec![ForestAlternative { children: vec![1] }],
        error_meta: ErrorMeta::default(),
    };
    let child = leaf(1, num, (0, source.len()));

    let mut nodes = HashMap::new();
    nodes.insert(0, root.clone());
    nodes.insert(1, child);

    let forest = Forest::from_parse_forest_for_test(ParseForest {
        roots: vec![root],
        nodes,
        grammar: grammar.clone(),
        source: source.to_string(),
        next_node_id: 2,
    });

    (forest, grammar, parse_table)
}

fn constructed_error_only_forest(grammar: Grammar) -> Forest {
    let root = ForestNode {
        id: 0,
        symbol: adze_glr_core::parse_forest::ERROR_SYMBOL,
        span: (0, 1),
        alternatives: vec![ForestAlternative { children: vec![] }],
        error_meta: ErrorMeta {
            is_error: true,
            missing: false,
            cost: 1,
        },
    };
    let mut nodes = HashMap::new();
    nodes.insert(0, root.clone());

    Forest::from_parse_forest_for_test(ParseForest {
        roots: vec![root],
        nodes,
        grammar,
        source: "x".to_string(),
        next_node_id: 1,
    })
}

fn find_node_by_kind<'a>(
    node: adze::document::AdzeNode<'a>,
    kind: &str,
) -> Option<adze::document::AdzeNode<'a>> {
    if node.kind_name() == Some(kind) {
        return Some(node);
    }
    for index in 0..node.child_count() {
        if let Some(child) = node.child(index)
            && let Some(found) = find_node_by_kind(child, kind)
        {
            return Some(found);
        }
    }
    None
}

// SPEC-0007 B6 indexes canonical alternatives, not wrap_forest retention order.
// The literal keys begin (0, 1, 2, ...) and (0, 2, 2, ...), so the independently
// expected selected tree 0..1 is canonical alternative 0 after reordering.
fn expected_constructed_summary() -> AmbiguitySummary {
    AmbiguitySummary {
        span: 0..2,
        selected: Some(0),
        selection_reason: SelectionReason::StableStructuralTieBreak,
        alternatives: vec![
            AlternativeSummary {
                index: 0,
                root_symbol: SymbolId(2),
                span: 0..1,
                dynamic_precedence: 0,
                in_error: false,
                cost: 0,
                node_count: 2,
            },
            AlternativeSummary {
                index: 1,
                root_symbol: SymbolId(2),
                span: 0..2,
                dynamic_precedence: 0,
                in_error: false,
                cost: 0,
                node_count: 2,
            },
        ],
    }
}

fn assert_selected_constructed_tree(root: &adze::subtree::Subtree, summary: &AmbiguitySummary) {
    assert_eq!(root.node.symbol_id, SymbolId(2));
    assert_eq!(root.node.byte_range, 0..1);
    assert!(!root.node.is_error);
    assert_eq!(root.dynamic_prec, 0);
    assert_eq!(root.children.len(), 1);
    let edge = &root.children[0];
    assert_eq!(edge.field_id, adze::subtree::FIELD_NONE);
    assert_eq!(edge.subtree.node.symbol_id, SymbolId(1));
    assert_eq!(edge.subtree.node.byte_range, 0..1);
    assert!(!edge.subtree.node.is_error);
    assert_eq!(edge.subtree.dynamic_prec, 0);
    assert!(edge.subtree.children.is_empty());
    let selected = &summary.alternatives[summary.selected.expect("known canonical selection")];
    assert_eq!(selected.root_symbol, root.node.symbol_id);
    assert_eq!(selected.span, root.node.byte_range);
    assert_eq!(selected.node_count, 2);
}

fn assert_selected_constructed_document(
    root: adze::document::AdzeNode<'_>,
    summary: &AmbiguitySummary,
) {
    assert_eq!(root.symbol_id(), SymbolId(2));
    assert_eq!(root.byte_range(), 0..1);
    assert!(!root.is_error());
    assert_eq!(root.child_count(), 1);
    let child = root.child(0).expect("selected direct token child");
    assert_eq!(child.symbol_id(), SymbolId(1));
    assert_eq!(child.byte_range(), 0..1);
    assert!(!child.is_error());
    assert_eq!(child.child_count(), 0);
    let selected = &summary.alternatives[summary.selected.expect("known canonical selection")];
    assert_eq!(selected.root_symbol, root.symbol_id());
    assert_eq!(selected.span, root.byte_range());
    assert_eq!(selected.node_count, 2);
}

#[test]
fn test_materialize_streaming_forest_constructed_roots_selects_deterministically() {
    let grammar = tiny_grammar();
    let parse_table = empty_parse_table(grammar.clone());
    let forest = constructed_ambiguous_forest(grammar.clone());

    let first = materialize_streaming_forest(&forest, &TEST_LANGUAGE, &parse_table, &grammar)
        .expect("constructed forest should materialize");
    let second = materialize_streaming_forest(&forest, &TEST_LANGUAGE, &parse_table, &grammar)
        .expect("constructed forest should materialize again");

    let first_summary = first
        .ambiguities
        .as_ref()
        .expect("two roots should produce an ambiguity summary");
    let second_summary = second
        .ambiguities
        .as_ref()
        .expect("second materialization should retain ambiguity");

    assert_eq!(first_summary, &expected_constructed_summary());
    assert_eq!(second_summary, &expected_constructed_summary());
    assert_selected_constructed_tree(&first.root, first_summary);
    assert_selected_constructed_tree(&second.root, second_summary);
    assert_eq!(first_summary.selected, second_summary.selected);
    assert_eq!(first_summary.alternatives, second_summary.alternatives);
    assert_eq!(first.root.node.byte_range, 0..1);
    assert_eq!(second.root.node.byte_range, first.root.node.byte_range);
    assert_eq!(second.root.node.symbol_id, first.root.node.symbol_id);
}

#[test]
fn test_clean_or_cheaper_root_wins_before_structural_order() {
    let grammar = tiny_grammar();
    let table = empty_parse_table(grammar.clone());
    let skipped = ErrorMeta {
        is_error: true,
        cost: 3,
        ..Default::default()
    };
    for right in [ErrorMeta::default(), ErrorMeta { cost: 1, ..skipped }] {
        let forest = ambiguous_with_recovery(grammar.clone(), skipped, right);
        let parsed =
            materialize_streaming_forest(&forest, &TEST_LANGUAGE, &table, &grammar).unwrap();
        assert_eq!(parsed.root.node.byte_range, 0..2);
        let summary = parsed.ambiguities.unwrap();
        assert_eq!(summary.selection_reason, SelectionReason::ErrorCost);
        assert_eq!(summary.selected, Some(1));
        assert!(summary.alternatives[0].in_error);
        assert_eq!(summary.alternatives[0].cost, 3);
        assert_eq!(summary.alternatives[1].in_error, right.is_error);
        assert_eq!(summary.alternatives[1].cost, right.cost as usize);
    }
}

#[test]
fn test_materialize_streaming_forest_document_preserves_selected_and_ambiguity_facts() {
    let grammar = tiny_grammar();
    let parse_table = empty_parse_table(grammar.clone());
    let forest = constructed_ambiguous_forest(grammar.clone());
    let source = "aa";

    let first = materialize_streaming_forest_document(
        source,
        &forest,
        &TEST_LANGUAGE,
        "streaming_forest_document",
        &grammar,
        &parse_table,
    )
    .expect("document materialization should succeed");
    let second = materialize_streaming_forest_document(
        source,
        &forest,
        &TEST_LANGUAGE,
        "streaming_forest_document",
        &grammar,
        &parse_table,
    )
    .expect("document materialization should be repeatable");

    assert!(first.diagnostics().is_empty());
    assert_eq!(first.ambiguities().len(), 1);
    assert_eq!(second.ambiguities(), first.ambiguities());

    let summary = &first.ambiguities()[0];
    assert_eq!(summary, &expected_constructed_summary());
    assert_selected_constructed_document(first.tree().root(), summary);
    assert_selected_constructed_document(second.tree().root(), &second.ambiguities()[0]);

    assert_eq!(first.tree().root().byte_range(), 0..1);
    assert_eq!(
        second.tree().root().byte_range(),
        first.tree().root().byte_range()
    );
}

#[test]
fn test_materialize_streaming_forest_canonical_selection_survives_retention_and_arena_permutations()
{
    #[repr(transparent)]
    struct Names([*const u8; 4]);
    // SAFETY: all pointers refer to immutable static NUL-terminated names.
    unsafe impl Sync for Names {}
    static NAMES: Names = Names([
        SYMBOL_EOF.as_ptr(),
        SYMBOL_A.as_ptr(),
        SYMBOL_S.as_ptr(),
        c"wrapped".as_ptr().cast(),
    ]);
    static METADATA: [u8; 4] = [0x01, 0x01, 0x03, 0x03];
    static LANGUAGE: TSLanguage = TSLanguage {
        symbol_count: 4,
        symbol_names: NAMES.0.as_ptr(),
        symbol_metadata: METADATA.as_ptr(),
        ..TEST_LANGUAGE
    };
    let grammar = GrammarBuilder::new("same_span_ambiguity")
        .token("a", "a")
        .rule("s", vec!["a"])
        .rule("s", vec!["wrapped"])
        .rule("wrapped", vec!["a"])
        .start("s")
        .build();
    assert_eq!(grammar.find_symbol_by_name("a"), Some(SymbolId(1)));
    assert_eq!(grammar.start_symbol(), Some(SymbolId(2)));
    assert_eq!(grammar.find_symbol_by_name("wrapped"), Some(SymbolId(3)));
    let parse_table = empty_parse_table(grammar.clone());
    // Both derivations cover the actual source "a": s -> a and s -> wrapped
    // -> a. Their first differing child symbol is 1 versus 3, so the direct
    // tree wins the declared structural key regardless of node IDs/discovery.
    let expected = AmbiguitySummary {
        span: 0..1,
        selected: Some(0),
        selection_reason: SelectionReason::StableStructuralTieBreak,
        alternatives: vec![
            AlternativeSummary {
                index: 0,
                root_symbol: SymbolId(2),
                span: 0..1,
                dynamic_precedence: 0,
                in_error: false,
                cost: 0,
                node_count: 2,
            },
            AlternativeSummary {
                index: 1,
                root_symbol: SymbolId(2),
                span: 0..1,
                dynamic_precedence: 0,
                in_error: false,
                cost: 0,
                node_count: 3,
            },
        ],
    };
    for [direct_id, nested_id, wrapper_id, leaf_id] in [[0, 1, 2, 3], [42, 7, 99, 21]] {
        for reverse in [false, true] {
            let token = leaf(leaf_id, SymbolId(1), (0, 1));
            let parent = |id, symbol, child| ForestNode {
                id,
                symbol: SymbolId(symbol),
                span: (0, 1),
                alternatives: vec![ForestAlternative {
                    children: vec![child],
                }],
                error_meta: ErrorMeta::default(),
            };
            let direct = parent(direct_id, 2, leaf_id);
            let wrapper = parent(wrapper_id, 3, leaf_id);
            let nested = parent(nested_id, 2, wrapper_id);
            let mut roots = vec![direct.clone(), nested.clone()];
            let mut nodes = vec![direct, nested, wrapper, token];
            if reverse {
                roots.reverse();
                nodes.reverse();
            }
            let forest = Forest::from_parse_forest_for_test(ParseForest {
                roots,
                nodes: nodes.into_iter().map(|node| (node.id, node)).collect(),
                grammar: grammar.clone(),
                source: "a".to_string(),
                next_node_id: 100,
            });
            // Equal root spans ensure wrapping preserves both tested orders.
            let retained = if reverse {
                [nested_id as u32, direct_id as u32]
            } else {
                [direct_id as u32, nested_id as u32]
            };
            assert_eq!(forest.view().roots(), retained);
            let parsed = materialize_streaming_forest(&forest, &LANGUAGE, &parse_table, &grammar)
                .expect("both constructed derivations are source-bounded");
            let summary = parsed.ambiguities.as_ref().expect("two distinct trees");
            assert_eq!(summary, &expected);
            assert_selected_constructed_tree(&parsed.root, summary);
            let document = materialize_streaming_forest_document(
                "a",
                &forest,
                &LANGUAGE,
                "same_span_ambiguity",
                &grammar,
                &parse_table,
            )
            .expect("constructed document should materialize");
            assert!(document.diagnostics().is_empty());
            assert_eq!(document.ambiguities(), std::slice::from_ref(&expected));
            assert_selected_constructed_document(
                document.tree().root(),
                &document.ambiguities()[0],
            );
        }
    }
}

#[test]
fn test_materialize_streaming_forest_document_preserves_fields_and_aliases() {
    let source = "42";
    let (forest, _, aligned) = constructed_alias_field_forest(source);
    let language = &alias_field_fixture::LANGUAGE;

    let decoded = decode_parse_table(language);
    assert_eq!(decoded.alias_sequences[0][0], Some(SymbolId(5)));
    assert_eq!(aligned.alias_sequences[0][0], Some(SymbolId(1)));
    for parse_table in [&aligned, &decoded] {
        let grammar = &parse_table.grammar;
        let parsed = materialize_streaming_forest(&forest, language, parse_table, grammar)
            .expect("alias/field forest should materialize subtree facts");
        assert_ne!(
            parsed.root.children[0].field_id,
            adze::subtree::FIELD_NONE,
            "forest materializer should preserve field ids on child edges"
        );

        let document = materialize_streaming_forest_document(
            source,
            &forest,
            language,
            "alias_field_fixture",
            grammar,
            parse_table,
        )
        .expect("alias/field forest should materialize");

        let root = document.tree().root();
        let child = root
            .child(0)
            .expect("start production should expose one child");
        let child_identity = child.identity();

        assert_eq!(
            root.edge_by_field_name("value")
                .map(|edge| edge.field_name()),
            Some(Some("value"))
        );
        // Public symbols are [0, 5, 9], even when the input used columns [0, 1, 2].
        assert_eq!(root.grammar_id(), SymbolId(9));
        assert_eq!(root.grammar_name(), Some("start"));
        assert_eq!(child.grammar_id(), SymbolId(5));
        assert_eq!(child.grammar_name(), Some("num"));
        let alias_symbol = SymbolId(5);
        assert_eq!(child_identity.alias_symbol_id(), Some(alias_symbol));
        assert!(child_identity.has_alias());
        assert_eq!(child_identity.visible_id(), alias_symbol);
    }
}

#[test]
fn test_materialize_streaming_forest_document_fielded_pair_preserves_native_edges() {
    let source = "123+";
    let (forest, grammar, parse_table) = constructed_fielded_pair_forest(source);
    let language = adze_example::fielded_typed_cst_contract::grammar::language();

    let document = materialize_streaming_forest_document(
        source,
        &forest,
        language,
        "fielded_typed_cst_contract",
        &grammar,
        &parse_table,
    )
    .expect("fielded pair forest should materialize");

    let parsed = materialize_streaming_forest(&forest, language, &parse_table, &grammar)
        .expect("fielded pair forest should materialize subtree facts");
    let pair_subtree = parsed
        .root
        .children
        .first()
        .map(|edge| edge.subtree.as_ref())
        .expect("source_file root should wrap Pair");
    assert_ne!(
        pair_subtree.children[0].field_id,
        adze::subtree::FIELD_NONE,
        "Pair left child should retain field id in materialized subtree"
    );
    assert_ne!(
        pair_subtree.children[1].field_id,
        adze::subtree::FIELD_NONE,
        "Pair right child should retain field id in materialized subtree"
    );

    let pair = find_node_by_kind(document.tree().root(), "Pair")
        .or_else(|| {
            document
                .tree()
                .root()
                .child(0)
                .filter(|node| node.kind_name() == Some("Pair"))
        })
        .expect("materialized document should expose Pair node");

    assert_eq!(document.tree().root().grammar_name(), Some("source_file"));
    for (field, text) in [("left", "123"), ("right", "+")] {
        let child = pair
            .edge_by_field_name(field)
            .and_then(|edge| edge.child())
            .expect("field");
        assert_eq!(&source[child.byte_range()], text);
    }

    let left_range = pair_subtree.children[0].subtree.node.byte_range.clone();
    let right_range = pair_subtree.children[1].subtree.node.byte_range.clone();
    assert_eq!(&source[left_range], "123");
    assert_eq!(&source[right_range], "+");
}

fn table_symbol_for_public_grammar_id(language: &TSLanguage, public_id: SymbolId) -> SymbolId {
    if !language.public_symbol_map.is_null() {
        let public_symbols = unsafe {
            std::slice::from_raw_parts(language.public_symbol_map, language.symbol_count as usize)
        };
        if let Some(index) = public_symbols
            .iter()
            .position(|candidate| *candidate == public_id.0)
        {
            return SymbolId(index as u16);
        }
    }
    public_id
}

fn forest_from_reference_document(
    reference: &adze::document::AdzeDocument,
    language: &'static TSLanguage,
    grammar: Grammar,
) -> Forest {
    let source = reference.source_text().to_string();
    let mut nodes = HashMap::new();
    let mut next_id = 1usize;

    fn build_node(
        node: adze::document::AdzeNode<'_>,
        id: usize,
        language: &'static TSLanguage,
        nodes: &mut HashMap<usize, ForestNode>,
        next_id: &mut usize,
    ) -> ForestNode {
        let mut children = Vec::new();
        for index in 0..node.child_count() {
            let child = node.child(index).expect("child should exist");
            let child_id = *next_id;
            *next_id += 1;
            children.push(child_id);
            let child_node = build_node(child, child_id, language, nodes, next_id);
            nodes.insert(child_id, child_node);
        }
        let range = node.byte_range();
        ForestNode {
            id,
            symbol: table_symbol_for_public_grammar_id(language, node.grammar_id()),
            span: (range.start, range.end),
            alternatives: vec![ForestAlternative { children }],
            error_meta: ErrorMeta::default(),
        }
    }

    let root_node = build_node(
        reference.tree().root(),
        0,
        language,
        &mut nodes,
        &mut next_id,
    );
    nodes.insert(0, root_node.clone());
    Forest::from_parse_forest_for_test(ParseForest {
        roots: vec![root_node],
        nodes,
        grammar,
        source,
        next_node_id: next_id,
    })
}

#[test]
fn test_standalone_aligned_forest_preserves_public_node_names() {
    let source = "1+2";
    let language = adze_example::ambiguous_expr::grammar::language();
    let reference = adze::__private::parse_document(source, || language, "ambiguous_expr")
        .expect("reference document");
    let (grammar, table) = aligned_parse_table(language);
    let forest = forest_from_reference_document(&reference, language, grammar.clone());
    let document = materialize_streaming_forest_document(
        source,
        &forest,
        language,
        "ambiguous_expr",
        &grammar,
        &table,
    )
    .expect("materialized document");
    let root = document.tree().root();
    assert_eq!(root.grammar_id(), reference.tree().root().grammar_id());
    assert_eq!(root.kind_name(), Some("source_file"));
    assert_eq!(root.child(0).expect("expression").kind_name(), Some("Expr"));
    assert_eq!(
        document.language().symbols(),
        reference.language().symbols()
    );
}

#[test]
fn test_materialize_streaming_forest_document_preserves_reference_tree_shape() {
    let source = "1 + 2 + 3";
    let language = adze_example::typed_ast_contract::grammar::language();
    let grammar = decode_grammar(language);
    let parse_table = decode_parse_table(language);
    let reference = adze_example::typed_ast_contract::grammar::parse_document(source)
        .expect("reference parse_document should succeed for typed_ast fixture");
    let forest = forest_from_reference_document(&reference, language, grammar.clone());

    let document = materialize_streaming_forest_document(
        source,
        &forest,
        language,
        "typed_ast_contract",
        &grammar,
        &parse_table,
    )
    .expect("typed_ast forest should materialize into a document");

    assert_eq!(document.tree().node_count(), reference.tree().node_count());
    assert_eq!(
        document.tree().root().byte_range(),
        reference.tree().root().byte_range()
    );
    assert_eq!(
        document
            .tree()
            .root()
            .child(0)
            .and_then(|node| node.utf8_text().ok()),
        reference
            .tree()
            .root()
            .child(0)
            .and_then(|node| node.utf8_text().ok())
    );
    assert_eq!(document.source_text(), reference.source_text());
}

#[test]
fn test_materialize_streaming_forest_rejects_empty_roots() {
    let grammar = tiny_grammar();
    let parse_table = empty_parse_table(grammar.clone());
    let forest = Forest::from_parse_forest_for_test(ParseForest {
        roots: vec![],
        nodes: HashMap::new(),
        grammar: grammar.clone(),
        source: String::new(),
        next_node_id: 0,
    });

    let error = materialize_streaming_forest(&forest, &TEST_LANGUAGE, &parse_table, &grammar)
        .err()
        .expect("empty forest should not masquerade as a complete parse");

    assert!(
        error.to_string().contains("no complete parse roots"),
        "unexpected error: {error}"
    );
}

#[test]
fn test_materialize_streaming_forest_rejects_error_only_root() {
    let grammar = tiny_grammar();
    let parse_table = empty_parse_table(grammar.clone());
    let forest = constructed_error_only_forest(grammar.clone());

    let error = materialize_streaming_forest(&forest, &TEST_LANGUAGE, &parse_table, &grammar)
        .err()
        .expect("error-only root should not masquerade as a recovered complete parse");

    assert!(
        error
            .to_string()
            .contains("error-only root without a complete parse"),
        "unexpected error: {error}"
    );
}

#[test]
fn test_materialize_streaming_forest_document_error_forest_blocks_typed_extraction() {
    let grammar = tiny_grammar();
    let parse_table = empty_parse_table(grammar.clone());
    let forest = constructed_error_only_forest(grammar.clone());

    let materialize_error = materialize_streaming_forest_document(
        "x",
        &forest,
        &TEST_LANGUAGE,
        "tiny",
        &grammar,
        &parse_table,
    )
    .expect_err("error-only forest should fail document materialization");

    assert!(
        materialize_error
            .to_string()
            .contains("error-only root without a complete parse"),
        "unexpected error: {materialize_error}"
    );
}

#[derive(Debug, PartialEq, Eq)]
struct NodeFlagRecord {
    kind: Option<String>,
    byte_range: std::ops::Range<usize>,
    extra: bool,
    error: bool,
    missing: bool,
}

fn collect_node_flags(node: adze::document::AdzeNode<'_>, out: &mut Vec<NodeFlagRecord>) {
    out.push(NodeFlagRecord {
        kind: node.kind_name().map(str::to_string),
        byte_range: node.byte_range(),
        extra: node.is_extra(),
        error: node.is_error(),
        missing: node.is_missing(),
    });
    for index in 0..node.child_count() {
        if let Some(child) = node.child(index) {
            collect_node_flags(child, out);
        }
    }
}

fn constructed_recovered_parse_with_error_chunk(grammar: Grammar, source: &str) -> Forest {
    let start = grammar.start_symbol().expect("start symbol");
    let token_a = grammar.find_symbol_by_name("a").expect("token a");

    let root = ForestNode {
        id: 0,
        symbol: start,
        span: (0, source.len()),
        alternatives: vec![ForestAlternative {
            children: vec![1, 2, 3],
        }],
        error_meta: ErrorMeta::default(),
    };
    let left = leaf(1, token_a, (0, 1));
    let error = ForestNode {
        id: 2,
        symbol: ERROR_SYMBOL,
        span: (1, 2),
        alternatives: vec![ForestAlternative { children: vec![] }],
        error_meta: ErrorMeta {
            is_error: true,
            missing: false,
            cost: 1,
        },
    };
    let right = leaf(3, token_a, (2, source.len()));

    let mut nodes = HashMap::new();
    nodes.insert(0, root.clone());
    nodes.insert(1, left);
    nodes.insert(2, error);
    nodes.insert(3, right);

    Forest::from_parse_forest_for_test(ParseForest {
        roots: vec![root],
        nodes,
        grammar,
        source: source.to_string(),
        next_node_id: 4,
    })
}

fn constructed_recovered_parse_with_missing_terminal(grammar: Grammar, source: &str) -> Forest {
    let start = grammar.start_symbol().expect("start symbol");
    let token_a = grammar.find_symbol_by_name("a").expect("token a");

    let root = ForestNode {
        id: 0,
        symbol: start,
        span: (0, source.len()),
        alternatives: vec![ForestAlternative {
            children: vec![1, 2, 3],
        }],
        error_meta: ErrorMeta::default(),
    };
    let left = leaf(1, token_a, (0, 1));
    let missing = ForestNode {
        id: 2,
        symbol: token_a,
        span: (1, 1),
        alternatives: vec![ForestAlternative { children: vec![] }],
        error_meta: ErrorMeta {
            missing: true,
            is_error: false,
            cost: 1,
        },
    };
    let right = leaf(3, token_a, (2, source.len()));

    let mut nodes = HashMap::new();
    nodes.insert(0, root.clone());
    nodes.insert(1, left);
    nodes.insert(2, missing);
    nodes.insert(3, right);

    Forest::from_parse_forest_for_test(ParseForest {
        roots: vec![root],
        nodes,
        grammar,
        source: source.to_string(),
        next_node_id: 4,
    })
}

#[test]
fn test_materialize_streaming_forest_document_preserves_error_and_missing_flags() {
    let grammar = tiny_grammar();
    let parse_table = empty_parse_table(grammar.clone());
    let source = "aba";

    let error_forest = constructed_recovered_parse_with_error_chunk(grammar.clone(), source);
    let error_document = materialize_streaming_forest_document(
        source,
        &error_forest,
        &TEST_LANGUAGE,
        "streaming_forest_document",
        &grammar,
        &parse_table,
    )
    .expect("recovered forest with error chunk should materialize");

    let mut error_flags = Vec::new();
    collect_node_flags(error_document.tree().root(), &mut error_flags);
    assert!(
        error_flags
            .iter()
            .any(|record| record.error && !record.missing),
        "expected spanning error node, got {error_flags:?}"
    );
    assert!(
        error_flags.iter().any(|record| record.error),
        "error chunk should surface error facts on the tree"
    );

    let missing_forest = constructed_recovered_parse_with_missing_terminal(grammar.clone(), source);
    let missing_document = materialize_streaming_forest_document(
        source,
        &missing_forest,
        &TEST_LANGUAGE,
        "streaming_forest_document",
        &grammar,
        &parse_table,
    )
    .expect("recovered forest with missing terminal should materialize");

    let mut missing_flags = Vec::new();
    collect_node_flags(missing_document.tree().root(), &mut missing_flags);
    assert!(
        missing_flags
            .iter()
            .any(|record| record.missing && record.error && record.byte_range.is_empty()),
        "expected zero-width missing error node, got {missing_flags:?}"
    );
    assert!(
        missing_flags.iter().any(|record| record.error),
        "missing recovery should surface error facts on the tree"
    );
}

#[test]
fn test_materialize_streaming_forest_document_preserves_extras_from_reference() {
    let source = "1 + 2";
    let language = adze_example::typed_ast_contract::grammar::language();
    let grammar = decode_grammar(language);
    let parse_table = decode_parse_table(language);
    let reference = adze_example::typed_ast_contract::grammar::parse_document(source)
        .expect("reference parse_document should succeed for spaced fixture");
    let forest = forest_from_reference_document(&reference, language, grammar.clone());

    let document = materialize_streaming_forest_document(
        source,
        &forest,
        language,
        "typed_ast_contract",
        &grammar,
        &parse_table,
    )
    .expect("spaced typed_ast forest should materialize");

    let mut reference_flags = Vec::new();
    collect_node_flags(reference.tree().root(), &mut reference_flags);
    let mut materialized_flags = Vec::new();
    collect_node_flags(document.tree().root(), &mut materialized_flags);

    let reference_extra_ranges: Vec<_> = reference_flags
        .iter()
        .filter(|record| record.extra)
        .map(|record| record.byte_range.clone())
        .collect();
    let materialized_extra_ranges: Vec<_> = materialized_flags
        .iter()
        .filter(|record| record.extra)
        .map(|record| record.byte_range.clone())
        .collect();

    assert!(
        !reference_extra_ranges.is_empty(),
        "reference fixture should include grammar extras: {reference_flags:?}"
    );
    for extra_range in reference_extra_ranges {
        assert!(
            materialized_extra_ranges.contains(&extra_range),
            "materializer should preserve each reference extra span; got {materialized_extra_ranges:?}"
        );
    }
}

#[test]
fn test_materialize_streaming_forest_document_typed_ast_agrees_with_reference() {
    let source = "1 + 2 + 3";
    let language = adze_example::typed_ast_contract::grammar::language();
    let grammar = decode_grammar(language);
    let parse_table = decode_parse_table(language);
    let reference = adze_example::typed_ast_contract::grammar::parse_document(source)
        .expect("reference parse_document should succeed for typed_ast fixture");
    let forest = forest_from_reference_document(&reference, language, grammar.clone());

    let document = materialize_streaming_forest_document(
        source,
        &forest,
        language,
        "typed_ast_contract",
        &grammar,
        &parse_table,
    )
    .expect("typed_ast forest should materialize into a document");

    let materialized_ast = document
        .ast::<adze_example::typed_ast_contract::grammar::Expr>()
        .expect("materialized document should support typed extraction");
    let reference_ast = adze_example::typed_ast_contract::grammar::parse(source)
        .expect("reference typed parse should succeed");

    assert_eq!(materialized_ast, reference_ast);
}

#[test]
fn test_forest_aliases_follow_sparse_and_shared_production_slots() {
    // Both languages recognize start -> num using metadata which aliases
    // the child to start. Neither maps that rule to its own index.
    const UNARY: TSRule = TSRule {
        lhs: 2,
        rhs_len: 1,
        _pad: 0,
    };
    const BINARY: TSRule = TSRule {
        lhs: 2,
        rhs_len: 2,
        _pad: 0,
    };
    static SPARSE: TSLanguage = TSLanguage {
        production_id_count: 2,
        production_count: 2,
        production_id_map: [1u16].as_ptr(),
        production_lhs_index: [2u16, 2].as_ptr(),
        alias_map: [0u16, 1].as_ptr(),
        alias_sequences: [0u16, 2].as_ptr(),
        field_map_slices: [0u16, 0, 0, 1].as_ptr(),
        parse_actions: ptr::null(),
        ..alias_field_fixture::LANGUAGE
    };
    static SHARED: TSLanguage = TSLanguage {
        rule_count: 2,
        rules: [BINARY, UNARY].as_ptr(),
        production_id_map: [0u16, 0].as_ptr(),
        alias_sequences: [2u16].as_ptr(),
        small_parse_table: [1u16, 1, 2, 2, 0, 0x8002, 0, 0xffff].as_ptr(),
        ..alias_field_fixture::LANGUAGE
    };
    let (forest, _, _) = constructed_alias_field_forest("42");
    for language in [&SPARSE, &SHARED] {
        let decoded = decode_parse_table(language);
        let (_, aligned) = aligned_parse_table(language);
        for table in [&decoded, &aligned] {
            let doc = materialize_streaming_forest_document(
                "42",
                &forest,
                language,
                "mapped_alias",
                &table.grammar,
                table,
            )
            .expect("standalone forest");
            let root = doc.tree().root();
            let child = root.child(0).expect("value");
            assert_eq!(child.field_name(), Some("value"));
            assert_eq!(child.grammar_id(), SymbolId(5));
            assert_eq!(child.identity().alias_symbol_id(), Some(SymbolId(9)));
            assert_eq!(child.kind_name(), Some("start"));
        }
        assert_eq!(
            decoded.alias_sequences,
            vec![vec![Some(SymbolId(9))]; usize::from(language.rule_count)]
        );
    }
}

#[test]
fn test_driver_recovery_keeps_fields_and_aliases_on_the_real_slots() {
    use adze_glr_core::{Action, Driver, LexMode, ts_lexer::NextToken};
    use adze_ir::RuleId;
    static LANGUAGE: TSLanguage = TSLanguage {
        rules: [TSRule {
            lhs: 2,
            rhs_len: 2,
            _pad: 0,
        }]
        .as_ptr(),
        max_alias_sequence_length: 2,
        alias_sequences: [0u16, 2].as_ptr(),
        field_map_entries: [0u16, 1].as_ptr(),
        parse_actions: ptr::null(),
        ..alias_field_fixture::LANGUAGE
    };
    let (grammar, mut table) = aligned_parse_table(&LANGUAGE);
    table.initial_state = StateId(0);
    table.start_symbol = SymbolId(2);
    table.state_count = 4;
    table.lex_modes = vec![
        LexMode {
            lex_state: 0,
            external_lex_state: 0
        };
        4
    ];
    table.action_table = vec![vec![vec![]; 3]; 4];
    table.action_table[0][1] = vec![Action::Shift(StateId(1))];
    table.action_table[1][1] = vec![Action::Shift(StateId(2))];
    table.action_table[2][0] = vec![Action::Reduce(RuleId(0))];
    table.action_table[3][0] = vec![Action::Accept];
    table.goto_table = vec![vec![StateId(u16::MAX); 3]; 4];
    table.goto_table[0][2] = StateId(3);
    let mut driver = Driver::new(&table);
    for input in ["42", "4λ2", "4", "42"] {
        let forest = driver
            .parse_streaming(
                input,
                |text, pos, _| {
                    let ch = text.get(pos..)?.chars().next()?;
                    Some(NextToken {
                        kind: if ch.is_ascii_digit() { 1 } else { 99 },
                        start: pos as u32,
                        end: (pos + ch.len_utf8()) as u32,
                    })
                },
                None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
            )
            .unwrap();
        // Recreate the selected one-level forest without the driver history.
        let view = forest.view();
        let id = view.roots()[0];
        let mut nodes = HashMap::new();
        let mut parent = leaf(0, SymbolId(2), (0, input.len()));
        for &child in view.best_children(id) {
            let next = nodes.len() + 1;
            let span = view.span(child);
            let mut copy = leaf(
                next,
                SymbolId(view.kind(child) as u16),
                (span.start as usize, span.end as usize),
            );
            copy.error_meta = view.error_meta(child);
            nodes.insert(next, copy);
            parent.alternatives[0].children.push(next);
        }
        nodes.insert(0, parent.clone());
        let detached = ParseForest {
            roots: vec![parent],
            next_node_id: nodes.len(),
            nodes,
            grammar: grammar.clone(),
            source: input.to_owned(),
        };
        let mut candidates = vec![forest];
        if input == "4λ2" {
            // Either the error symbol or the flag identifies a skipped chunk.
            for sentinel_only in [true, false] {
                let mut variant = detached.clone();
                let skipped = variant.nodes.get_mut(&2).unwrap();
                assert!(skipped.error_meta.is_error);
                if sentinel_only {
                    skipped.symbol = adze_glr_core::parse_forest::ERROR_SYMBOL;
                    skipped.error_meta.is_error = false;
                } else {
                    skipped.symbol = SymbolId(1);
                }
                candidates.push(Forest::from_parse_forest_for_test(variant));
            }
        }
        candidates.push(Forest::from_parse_forest_for_test(detached));
        for candidate in &candidates {
            let doc = materialize_streaming_forest_document(
                input, candidate, &LANGUAGE, "repaired", &grammar, &table,
            )
            .unwrap();
            let root = doc.tree().root();
            let last = if input == "4λ2" {
                let skipped = root.child(1).unwrap();
                assert_eq!(skipped.byte_range(), 1..3);
                assert!(skipped.is_error());
                assert_eq!(skipped.field_name(), None);
                assert_eq!(skipped.identity().alias_symbol_id(), None);
                2
            } else {
                1
            };
            let value = root.child(last).unwrap();
            assert_eq!(value.field_name(), Some("value"));
            assert_eq!(value.is_missing(), input == "4");
            if input == "4" {
                assert_eq!(value.byte_range(), 1..1);
                assert_eq!(value.identity().alias_symbol_id(), None);
            } else {
                assert_eq!(value.utf8_text().unwrap(), "2");
                assert_eq!(value.identity().alias_symbol_id(), Some(SymbolId(9)));
            }
        }
    }
}

#[test]
fn test_invalid_alias_column_cannot_impersonate_a_sparse_public_symbol() {
    // Only columns 0, 1 and 2 exist. Public ID 9 denotes column 2.
    static LANGUAGE: TSLanguage = TSLanguage {
        alias_sequences: [9u16].as_ptr(),
        parse_actions: ptr::null(),
        ..alias_field_fixture::LANGUAGE
    };
    let decoded = decode_parse_table(&LANGUAGE);
    let (_, aligned) = aligned_parse_table(&LANGUAGE);
    for table in [&decoded, &aligned] {
        assert_eq!(table.alias_sequences, vec![vec![None]]);
        let rule = table.grammar.all_rules().next().unwrap();
        assert_eq!(rule.rhs, vec![adze_ir::Symbol::NonTerminal(SymbolId(0))]);
    }
}

#[test]
fn test_driver_symbol_columns_survive_decoded_and_aligned_table_pairs() {
    use adze_glr_core::{Action, Driver};
    use adze_ir::RuleId;
    static LANGUAGE: TSLanguage = TSLanguage {
        alias_sequences: [2u16].as_ptr(),
        parse_actions: ptr::null(),
        ..alias_field_fixture::LANGUAGE
    };
    let decoded = decode_parse_table(&LANGUAGE);
    let (_, aligned) = aligned_parse_table(&LANGUAGE);
    for (input, terminal, start) in [(&decoded, 5, 9), (&aligned, 1, 2)] {
        let mut table = input.clone();
        table.initial_state = StateId(0);
        table.start_symbol = SymbolId(start);
        table.action_table = vec![vec![vec![]; 3]; 3];
        table.action_table[0][1] = vec![Action::Shift(StateId(1))];
        table.action_table[1][0] = vec![Action::Reduce(RuleId(0))];
        table.action_table[2][0] = vec![Action::Accept];
        table.goto_table = vec![vec![StateId(u16::MAX); 10]; 3];
        table.goto_table[0][2] = StateId(2);
        table.goto_table[0][usize::from(start)] = StateId(2);
        let forest = Driver::new(&table)
            .parse_tokens([(terminal, 0, 2)])
            .unwrap();
        for projection in [&decoded, &aligned] {
            let doc = materialize_streaming_forest_document(
                "42",
                &forest,
                &LANGUAGE,
                "driver_columns",
                &projection.grammar,
                projection,
            )
            .unwrap();
            assert_eq!(doc.tree().root().grammar_id(), SymbolId(9));
            let child = doc.tree().root().child(0).unwrap();
            assert_eq!(child.grammar_id(), SymbolId(5));
            assert_eq!(child.field_name(), Some("value"));
            assert_eq!(child.identity().alias_symbol_id(), Some(SymbolId(9)));
        }
    }
}

#[test]
fn test_empty_field_row_is_authoritative_after_a_malformed_production() {
    use adze_glr_core::{Action, Driver};
    use adze_ir::RuleId;
    const UNARY: TSRule = TSRule {
        lhs: 2,
        rhs_len: 1,
        _pad: 0,
    };
    const BINARY: TSRule = TSRule {
        lhs: 2,
        rhs_len: 2,
        _pad: 0,
    };
    static LANGUAGE: TSLanguage = TSLanguage {
        production_id_count: 2,
        production_count: 2,
        rule_count: 3,
        rules: [BINARY, UNARY, BINARY].as_ptr(),
        production_id_map: [u16::MAX, 0, 1].as_ptr(),
        production_lhs_index: [2u16, 2].as_ptr(),
        alias_map: [0u16, 1].as_ptr(),
        alias_sequences: [0u16, 0].as_ptr(),
        field_map_slices: [0u16, 0, 0, 1].as_ptr(),
        parse_actions: ptr::null(),
        ..alias_field_fixture::LANGUAGE
    };
    let (grammar, mut table) = aligned_parse_table(&LANGUAGE);
    assert!(!table.field_map.contains_key(&(RuleId(1), 0)));
    assert_eq!(table.field_map.get(&(RuleId(2), 0)), Some(&0));
    // Even if the caller supplied a stale reconstruction, the explicit
    // empty metadata row must remain empty.
    table.field_map.insert((RuleId(1), 0), 0);
    table.initial_state = StateId(0);
    table.start_symbol = SymbolId(2);
    table.action_table = vec![vec![vec![]; 3]; 3];
    table.action_table[0][1] = vec![Action::Shift(StateId(1))];
    table.action_table[1][0] = vec![Action::Reduce(RuleId(1))];
    table.action_table[2][0] = vec![Action::Accept];
    table.goto_table = vec![vec![StateId(u16::MAX); 3]; 3];
    table.goto_table[0][2] = StateId(2);
    let forest = Driver::new(&table).parse_tokens([(1, 0, 2)]).unwrap();
    let doc =
        materialize_streaming_forest_document("42", &forest, &LANGUAGE, "empty", &grammar, &table)
            .unwrap();
    assert_eq!(doc.tree().root().child(0).unwrap().field_name(), None);
}

#[test]
fn test_driver_keeps_alias_distinct_reductions_with_equal_child_symbols() {
    use adze_glr_core::{Action, Driver};
    use adze_ir::RuleId;
    const UNARY: TSRule = TSRule {
        lhs: 2,
        rhs_len: 1,
        _pad: 0,
    };
    static LANGUAGE: TSLanguage = TSLanguage {
        production_id_count: 2,
        production_count: 2,
        rule_count: 2,
        rules: [UNARY, UNARY].as_ptr(),
        production_id_map: [0u16, 1].as_ptr(),
        production_lhs_index: [2u16, 2].as_ptr(),
        alias_map: [0u16, 1].as_ptr(),
        alias_sequences: [1u16, 2].as_ptr(),
        field_map_slices: [0u16, 0, 0, 0].as_ptr(),
        parse_actions: ptr::null(),
        ..alias_field_fixture::LANGUAGE
    };
    let (grammar, mut table) = aligned_parse_table(&LANGUAGE);
    let (detached, _, _) = constructed_alias_field_forest("42");
    let error = materialize_streaming_forest(&detached, &LANGUAGE, &table, &grammar)
        .err()
        .expect("two aliased unit rules need the driver's selected reduction");
    assert!(error.to_string().contains("reduction identity"), "{error}");
    table.initial_state = StateId(0);
    table.start_symbol = SymbolId(2);
    table.action_table = vec![vec![vec![]; 3]; 3];
    table.action_table[0][1] = vec![Action::Shift(StateId(1))];
    table.action_table[2][0] = vec![Action::Accept];
    table.goto_table = vec![vec![StateId(u16::MAX); 3]; 3];
    table.goto_table[0][2] = StateId(2);
    let mut canonical = None;
    for order in [[0, 1], [1, 0]] {
        table.action_table[1][0] = order
            .into_iter()
            .map(|id| Action::Reduce(RuleId(id)))
            .collect();
        let forest = Driver::new(&table).parse_tokens([(1, 0, 2)]).unwrap();
        // Equal stacks share a root. Both reductions stay on that node.
        let [root] = forest.view().roots() else {
            panic!("expected one shared root")
        };
        assert_eq!(forest.reduction_rule(*root), Some(RuleId(order[0])));
        let [(_, later)] = forest.later_derivations(*root)[..] else {
            panic!("expected a second reduction")
        };
        assert_eq!(later, RuleId(order[1]));
        let doc = materialize_streaming_forest_document(
            "42",
            &forest,
            &LANGUAGE,
            "alias_tie",
            &grammar,
            &table,
        )
        .unwrap();
        let actual = doc.tree().root().child(0).unwrap().identity();
        assert_eq!(actual.grammar_id(), SymbolId(5));
        assert_eq!(actual.alias_symbol_id(), Some(SymbolId(5)));
        // Materializing the same forest via the public selected-tree
        // result must not discard the selected edge's display identity.
        let parsed = materialize_streaming_forest(&forest, &LANGUAGE, &table, &grammar).unwrap();
        let via_tree = adze::__private::adze_document_from_streaming_parse(
            "42",
            parsed,
            &LANGUAGE,
            "alias_tie",
            &grammar,
            &table,
        );
        let retained = via_tree.tree().root().child(0).unwrap().identity();
        assert_eq!(retained.alias_symbol_id(), actual.alias_symbol_id());
        assert_eq!(retained.grammar_id(), actual.grammar_id());
        assert_eq!(via_tree.ambiguities(), doc.ambiguities());
        let [summary] = doc.ambiguities() else {
            panic!("alias alternatives must survive canonicalization")
        };
        assert_eq!(summary.alternatives.len(), 2);
        assert_eq!(summary.selected, Some(0));
        assert_eq!(summary, canonical.get_or_insert_with(|| summary.clone()));

        let mut stale = table.clone();
        stale.rules[0].rhs_len = 2;
        let error = materialize_streaming_forest(&forest, &LANGUAGE, &stale, &grammar)
            .err()
            .expect("stale syntax table");
        assert!(error.to_string().contains("reduction 0"), "{error}");
    }
    // With equal structural keys, the retained action order cannot decide
    // which dynamic precedence is selected. Aliases cannot outrank it.
    for (earlier, later) in [(1, 9), (-9, -1)] {
        table.dynamic_prec_by_rule = vec![earlier, later];
        for second in [1, 2] {
            table.alias_sequences[1][0] = Some(SymbolId(second));
            for order in [[0, 1], [1, 0]] {
                table.action_table[1][0] = order
                    .into_iter()
                    .map(|id| Action::Reduce(RuleId(id)))
                    .collect();
                let forest = Driver::new(&table).parse_tokens([(1, 0, 2)]).unwrap();
                let parsed =
                    materialize_streaming_forest(&forest, &LANGUAGE, &table, &grammar).unwrap();
                assert_eq!(parsed.root.dynamic_prec, i32::from(later));
                let summary = parsed.ambiguities.unwrap();
                assert_eq!(summary.selection_reason, SelectionReason::DynamicPrecedence);
                assert_eq!(
                    summary.alternatives[summary.selected.unwrap()].dynamic_precedence,
                    i32::from(later)
                );
            }
        }
    }
}

#[test]
fn test_alias_rows_reject_misaligned_and_unknown_production_slots() {
    static MISALIGNED: TSLanguage = TSLanguage {
        max_alias_sequence_length: 2,
        alias_map: [1u16].as_ptr(),
        alias_sequences: [0u16, 2].as_ptr(),
        ..alias_field_fixture::LANGUAGE
    };
    static UNKNOWN: TSLanguage = TSLanguage {
        production_id_map: [2u16].as_ptr(),
        ..alias_field_fixture::LANGUAGE
    };
    static LEGACY: TSLanguage = TSLanguage {
        production_id_map: ptr::null(),
        ..alias_field_fixture::LANGUAGE
    };
    assert_eq!(
        decode_parse_table(&MISALIGNED).alias_sequences,
        [vec![None, None]]
    );
    assert_eq!(decode_parse_table(&UNKNOWN).alias_sequences, [vec![None]]);
    assert_eq!(
        decode_parse_table(&LEGACY).alias_sequences,
        [vec![Some(SymbolId(5))]]
    );
}

/// Build a table whose rules keep their declared order in `RuleId`s.
fn table_for(mut grammar: Grammar) -> ParseTable {
    let first_follow = adze_glr_core::FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    adze_glr_core::build_lr1_automaton(&grammar, &first_follow).unwrap()
}

fn parse_letters(table: &ParseTable, input: &str) -> Forest {
    let tokens = input.char_indices().map(|(at, letter)| {
        let symbol = symbol_by_name(table, &letter.to_string());
        (u32::from(symbol.0), at as u32, at as u32 + 1)
    });
    adze_glr_core::Driver::new(table)
        .parse_tokens(tokens)
        .unwrap()
}

#[test]
fn test_selected_tree_is_first_in_canonical_order_for_every_alias_layout() {
    let grammar = GrammarBuilder::new("alias_layouts")
        .token("a", "a")
        .token("b", "b")
        .rule("s", vec!["e"])
        .rule("e", vec!["e", "e"])
        .rule("e", vec!["a"])
        .rule("e", vec!["a"])
        .rule("e", vec!["b"])
        .start("s")
        .build();
    let mut table = table_for(grammar);
    let alias = symbol_by_name(&table, "b");
    let slots: Vec<(usize, usize)> = table
        .rules
        .iter()
        .enumerate()
        .flat_map(|(rule, syntax)| (0..usize::from(syntax.rhs_len)).map(move |slot| (rule, slot)))
        .collect();
    assert!(slots.len() <= 8, "keep the layouts exhaustive: {slots:?}");
    let forests = ["ab", "ba", "aba", "aab"].map(|input| parse_letters(&table, input));
    let twins: Vec<usize> = (0..table.rules.len())
        .filter(|&rule| {
            let shape = |rule: usize| (table.rules[rule].lhs, table.rules[rule].rhs_len);
            (0..table.rules.len()).any(|other| other != rule && shape(other) == shape(rule))
        })
        .collect();
    assert!(!twins.is_empty());

    for layout in 0u32..1 << slots.len() {
        table.alias_sequences = table
            .rules
            .iter()
            .map(|rule| vec![None; usize::from(rule.rhs_len)])
            .collect();
        for (bit, &(rule, slot)) in slots.iter().enumerate() {
            if layout & (1 << bit) != 0 {
                table.alias_sequences[rule][slot] = Some(alias);
            }
        }
        for preferred in [None, twins.first().copied()] {
            table.dynamic_prec_by_rule = (0..table.rules.len())
                .map(|rule| i16::from(Some(rule) == preferred))
                .collect();
            for forest in &forests {
                let parsed =
                    materialize_streaming_forest(forest, &TEST_LANGUAGE, &table, &table.grammar)
                        .unwrap();
                let Some(summary) = parsed.ambiguities else {
                    continue;
                };
                // Alternatives come in structural key order.
                let score = |at: &adze::glr_parser::AlternativeSummary| at.dynamic_precedence;
                let best = summary.alternatives.iter().map(score).max().unwrap();
                let first = summary.alternatives.iter().position(|at| score(at) == best);
                assert_eq!(
                    summary.selected, first,
                    "aliases {layout:#b}, {preferred:?}"
                );
            }
        }
    }
}

#[test]
fn test_duplicate_derivations_do_not_hide_a_different_parse() {
    let mut rhs = vec!["x"];
    rhs.extend(["y"; 11]);
    let grammar = GrammarBuilder::new("duplicates")
        .token("a", "a")
        .token("b", "b")
        .rule("s", rhs)
        .rule("x", vec!["a"])
        .rule("x", vec!["a"])
        .rule("y", vec!["b"])
        .rule("y", vec!["b"])
        .start("s")
        .build();
    let mut table = table_for(grammar);
    let x = symbol_by_name(&table, "x");
    let aliased = table.rules.iter().position(|rule| rule.lhs == x).unwrap();
    table.alias_sequences = vec![vec![None; 12]; table.rules.len()];
    table.alias_sequences[aliased][0] = Some(symbol_by_name(&table, "b"));

    let forest = parse_letters(&table, "abbbbbbbbbbb");
    let parsed =
        materialize_streaming_forest(&forest, &TEST_LANGUAGE, &table, &table.grammar).unwrap();
    let summary = parsed
        .ambiguities
        .expect("x has two visibly different parses");
    assert_eq!(summary.alternatives.len(), 2);
    assert_eq!(
        summary.selection_reason,
        SelectionReason::StableStructuralTieBreak
    );
}

#[test]
fn test_summary_size_is_bounded_when_losing_trees_are_larger() {
    const CHAIN: usize = 100;
    let names: Vec<String> = (0..CHAIN).map(|level| format!("c{level}")).collect();
    let mut long = vec!["c0"; 118];
    long.extend(["x"; 10]);
    let mut builder = GrammarBuilder::new("large_losers")
        .token("a", "a")
        .token("b", "b")
        .rule("s", vec!["a"; 128])
        .rule("s", long)
        .rule("x", vec!["a"])
        .rule("x", vec!["a"])
        .start("s");
    for pair in names.windows(2) {
        builder = builder.rule(&pair[0], vec![pair[1].as_str()]);
    }
    let mut table = table_for(builder.rule(&names[CHAIN - 1], vec!["a"]).build());
    let x = symbol_by_name(&table, "x");
    let aliased = table.rules.iter().position(|rule| rule.lhs == x).unwrap();
    table.alias_sequences = vec![vec![None; 128]; table.rules.len()];
    table.alias_sequences[aliased][0] = Some(symbol_by_name(&table, "b"));
    // Prefer the small tree.
    let s = symbol_by_name(&table, "s");
    let flat = |rule: &adze_glr_core::ParseRule| rule.lhs == s && rule.rhs_len == 128;
    let small = table.rules.iter().position(flat).unwrap();
    table.dynamic_prec_by_rule = vec![0; table.rules.len()];
    table.dynamic_prec_by_rule[small] = 1;

    let forest = parse_letters(&table, &"a".repeat(128));
    let parsed =
        materialize_streaming_forest(&forest, &TEST_LANGUAGE, &table, &table.grammar).unwrap();
    let summary = parsed.ambiguities.unwrap();
    let nodes: usize = summary.alternatives.iter().map(|at| at.node_count).sum();
    assert!(summary.alternatives.len() > 1);
    assert!(nodes <= 1 << 20, "summary visited {nodes} nodes");
}

#[test]
fn test_selection_among_many_derivations_of_one_node_is_not_quadratic() {
    // 27 tokens split into six runs: C(26, 5) derivations of one node.
    let grammar = GrammarBuilder::new("six_runs")
        .token("a", "a")
        .rule("s", vec!["l"; 6])
        .rule("l", vec!["a"])
        .rule("l", vec!["a", "l"])
        .start("s")
        .build();
    let table = table_for(grammar);
    let forest = parse_letters(&table, &"a".repeat(27));
    let root = forest.view().roots()[0];
    assert_eq!(forest.later_derivations(root).len() + 1, 65_780);

    let started = std::time::Instant::now();
    let parsed =
        materialize_streaming_forest(&forest, &TEST_LANGUAGE, &table, &table.grammar).unwrap();
    let elapsed = started.elapsed();
    let widths: Vec<_> = parsed
        .root
        .children
        .iter()
        .map(|edge| {
            let range = &edge.subtree.node.byte_range;
            range.end - range.start
        })
        .collect();
    // Shorter spans come first in canonical order.
    assert_eq!(widths, [1, 1, 1, 1, 1, 22]);
    // Comparing every pair took over 15 seconds in an optimized build.
    assert!(elapsed.as_secs() < 30, "{elapsed:?}");
}

#[test]
fn test_selection_does_not_walk_shared_subtrees_again() {
    // A left-recursive list whose every element has two readings.
    let grammar = GrammarBuilder::new("two_readings")
        .token("a", "a")
        .rule("s", vec!["s", "x"])
        .rule("s", vec!["s", "y"])
        .rule("s", vec!["x"])
        .rule("x", vec!["a"])
        .rule("y", vec!["a"])
        .start("s")
        .build();
    let table = table_for(grammar);
    let forest = parse_letters(&table, &"a".repeat(20_000));

    let started = std::time::Instant::now();
    let parsed =
        materialize_streaming_forest(&forest, &TEST_LANGUAGE, &table, &table.grammar).unwrap();
    let elapsed = started.elapsed();
    assert_eq!(parsed.root.node.byte_range, 0..20_000);
    // Walking both prefixes at each element took 38 seconds when optimized.
    assert!(elapsed.as_secs() < 30, "{elapsed:?}");
}
