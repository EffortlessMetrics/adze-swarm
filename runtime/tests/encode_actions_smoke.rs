#![cfg(test)]

mod support {
    // we already use these in golden tests; reuse the same support tree
    pub mod language_builder; // encode_actions
}

use adze_glr_core::{Action, ParseRule, ParseTable, SymbolMetadata};
use adze_ir::{RuleId, StateId, SymbolId};
use support::language_builder::encode_actions;

#[test]
fn encode_actions_minimal() {
    // Build a tiny table: 2 states × 3 terminals (including EOF) and one nonterminal
    // (0,0) -> Shift to state 1
    // (0,1) -> Reduce by rule 0 (lhs=S3, rhs_len=2)
    // (1,2) -> Accept
    let grammar = adze_ir::Grammar::new("toy".into());

    let table = ParseTable {
        grammar,
        state_count: 2,
        index_to_symbol: (0..4).map(SymbolId).collect(),
        symbol_count: 4,
        symbol_to_index: (0..4).map(|id| (SymbolId(id), usize::from(id))).collect(),
        symbol_metadata: (0..4)
            .map(|id| SymbolMetadata {
                name: format!("s{id}"),
                is_visible: true,
                is_named: false,
                is_supertype: false,
                is_terminal: id < 3,
                is_extra: false,
                is_fragile: false,
                symbol_id: SymbolId(id),
            })
            .collect(),
        rules: vec![ParseRule {
            lhs: SymbolId(3),
            rhs_len: 2,
        }],
        action_table: vec![
            vec![
                vec![Action::Shift(StateId(1))],
                vec![Action::Reduce(RuleId(0))],
                vec![],
                vec![],
            ],
            vec![vec![], vec![], vec![Action::Accept], vec![]],
        ],
        eof_symbol: SymbolId(2),
        start_symbol: SymbolId(3),
        goto_table: vec![
            vec![StateId(0), StateId(0), StateId(0), StateId(1)],
            vec![StateId(u16::MAX); 4],
        ],
        external_scanner_states: vec![vec![], vec![]],
        nonterminal_to_index: [(SymbolId(3), 3)].into_iter().collect(),
        goto_indexing: adze_glr_core::GotoIndexing::NonterminalMap,
        initial_state: StateId(0),
        token_count: 3,
        external_token_count: 0,
        lex_modes: vec![
            adze_glr_core::LexMode {
                lex_state: 0,
                external_lex_state: 0
            };
            2
        ],
        extras: vec![],
        dynamic_prec_by_rule: vec![0],
        rule_assoc_by_rule: vec![0],
        alias_sequences: vec![vec![]],
        field_names: vec![],
        field_map: std::collections::BTreeMap::new(),
    };

    // Terminal cells reference the action pool. Nonterminals store raw states.
    let (ts_actions, flat) = encode_actions(&table);

    assert_eq!(flat.len(), 8);
    assert_eq!(flat[3], 1, "GOTO(0, S3) must store its destination");
    assert_eq!(flat[7], 0, "the absent GOTO sentinel must map to zero");

    // 0 = error, others are interned, so just assert the shape & the key cases:
    // (0,0) Shift, (0,1) Reduce(lhs=S3, rhs_len=2), (1,2) Accept
    let idx_00 = flat[0] as usize; // Row 0, column 0
    let idx_01 = flat[1] as usize; // Row 0, column 1
    let idx_12 = flat[table.symbol_count + 2] as usize;

    let a00 = ts_actions[idx_00];
    let a01 = ts_actions[idx_01];
    let a12 = ts_actions[idx_12];

    // action_type: 0=Error, 1=Shift, 3=Reduce, 4=Accept (per ts_spec.md)
    assert_eq!(a00.action_type, 1, "expected Shift at (0,0)");
    assert_eq!(a01.action_type, 3, "expected Reduce at (0,1)");
    assert_eq!(
        a01.child_count, 2,
        "rhs_len should be encoded in child_count"
    );
    assert_eq!(a01.symbol, 0, "reduce encodes rule_id (0) in symbol field");
    assert_eq!(a12.action_type, 4, "expected Accept at (1,2)");
}
