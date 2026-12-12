//! Trip-wire test to prevent regression of debug_error_stats to silent zeros
#![cfg(not(feature = "strict-invariants"))]

use adze_glr_core::{Action, Driver, LexMode, ParseRule, ParseTable};
use adze_ir::{RuleId, StateId, SymbolId};
use std::collections::BTreeMap;

// S -> 'a' 'b' | 'c'. Both cases need the accepting state reached by
// goto(0, S), whether the 'b' was shifted from input or inserted at EOF.
fn parse_table() -> ParseTable {
    ParseTable {
        action_table: vec![
            // State 0: initial
            vec![
                vec![],                          // 0: ERROR
                vec![Action::Shift(StateId(1))], // 1: 'a'
                vec![],                          // 2: 'b'
                vec![Action::Shift(StateId(3))], // 3: 'c'
                vec![],                          // 4: EOF
            ],
            // State 1: after 'a'
            vec![
                vec![],                          // 0: ERROR
                vec![],                          // 1: 'a'
                vec![Action::Shift(StateId(2))], // 2: 'b'
                vec![],                          // 3: 'c'
                vec![],                          // 4: EOF
            ],
            // State 2: after 'a' 'b'
            vec![
                vec![],                          // 0: ERROR
                vec![],                          // 1: 'a'
                vec![],                          // 2: 'b'
                vec![],                          // 3: 'c'
                vec![Action::Reduce(RuleId(0))], // 4: EOF -> reduce S -> 'a' 'b'
            ],
            // State 3: after 'c'
            vec![
                vec![],                          // 0: ERROR
                vec![],                          // 1: 'a'
                vec![],                          // 2: 'b'
                vec![],                          // 3: 'c'
                vec![Action::Reduce(RuleId(1))], // 4: EOF -> reduce S -> 'c'
            ],
            // State 4: after S (accept state)
            vec![
                vec![],               // 0: ERROR
                vec![],               // 1: 'a'
                vec![],               // 2: 'b'
                vec![],               // 3: 'c'
                vec![Action::Accept], // 4: EOF -> accept
            ],
        ],
        goto_table: vec![
            vec![StateId(4)], // State 0: goto[S] = 4
            vec![StateId(0)], // State 1: no gotos
            vec![StateId(0)], // State 2: no gotos
            vec![StateId(0)], // State 3: no gotos
            vec![StateId(0)], // State 4: no gotos
        ],
        rules: vec![
            ParseRule {
                lhs: SymbolId(5),
                rhs_len: 2,
            }, // S -> 'a' 'b'
            ParseRule {
                lhs: SymbolId(5),
                rhs_len: 1,
            }, // S -> 'c'
        ],
        state_count: 5,
        symbol_count: 6,
        symbol_to_index: {
            let mut map = BTreeMap::new();
            map.insert(SymbolId(0), 4); // EOF (normalized to 0)
            map.insert(SymbolId(1), 1); // 'a'
            map.insert(SymbolId(2), 2); // 'b'
            map.insert(SymbolId(3), 3); // 'c'
            map.insert(SymbolId(5), 0); // S (nonterminal, reuses index 0)
            map
        },
        index_to_symbol: vec![],
        external_scanner_states: vec![],
        nonterminal_to_index: {
            let mut map = BTreeMap::new();
            map.insert(SymbolId(5), 0); // S
            map
        },
        goto_indexing: adze_glr_core::GotoIndexing::NonterminalMap,
        eof_symbol: SymbolId(0),
        start_symbol: SymbolId(5),
        grammar: adze_ir::Grammar::new("test".to_string()),
        initial_state: StateId(0),
        token_count: 4, // ERROR, 'a', 'b', 'c'
        external_token_count: 0,
        symbol_metadata: vec![],
        lex_modes: vec![
            LexMode {
                lex_state: 0,
                external_lex_state: 0
            };
            5
        ],
        extras: vec![],
        dynamic_prec_by_rule: vec![],
        rule_assoc_by_rule: vec![],
        alias_sequences: vec![],
        field_names: vec![],
        field_map: BTreeMap::new(),
    }
}

#[test]
fn test_error_stats_not_stubbed() {
    let table = parse_table();
    let forest = Driver::new(&table)
        .parse_tokens([(1, 0, 1), (0, 1, 1)])
        .expect("recover the missing 'b' at EOF");
    let view = forest.view();
    let children = view.best_children(view.roots()[0]);
    assert_eq!(children.len(), 2);
    assert_eq!(view.kind(children[0]), 1);
    assert!(!view.error_meta(children[0]).missing);
    let b = children[1];
    assert_eq!(view.kind(b), 2);
    assert!(view.error_meta(b).missing);
    assert_eq!(view.span(b).start..view.span(b).end, 1..1);
    assert_eq!(view.error_meta(b).cost, 1);
    #[cfg(any(feature = "test-api", feature = "test_helpers"))]
    assert_eq!(forest.debug_error_stats(), (false, 1, 1));
}

#[test]
fn test_clean_parse_has_zero_errors() {
    let table = parse_table();
    // Token coordinates are half-open byte ranges, including zero-width EOF.
    let forest = Driver::new(&table)
        .parse_tokens([(1, 0, 1), (2, 1, 2), (0, 2, 2)])
        .expect("parse 'ab' without recovery");
    let view = forest.view();
    let children = view.best_children(view.roots()[0]);
    assert_eq!(children.len(), 2);
    assert_eq!(view.kind(children[1]), 2);
    assert_eq!(
        view.span(children[1]).start..view.span(children[1]).end,
        1..2
    );
    for &child in children {
        let meta = view.error_meta(child);
        assert!(!meta.missing && !meta.is_error);
        assert_eq!(meta.cost, 0);
    }
    #[cfg(any(feature = "test-api", feature = "test_helpers"))]
    assert_eq!(forest.debug_error_stats(), (false, 0, 0));
}
