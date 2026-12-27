//! A scanner's valid-symbol mask must include the token that triggers a reduction.
use adze_glr_core::{
    Action, FirstFollowSets, GLRError, ParseTable, build_lex_modes_from_shiftable_terminals,
    build_lex_modes_from_usable_lookahead, build_lr1_automaton,
};
use adze_ir::{Grammar, StateId, builder::GrammarBuilder};

fn build(grammar: &Grammar) -> Result<ParseTable, GLRError> {
    build_lr1_automaton(grammar, &FirstFollowSets::compute(grammar)?)
}

#[test]
fn required_external_lookahead_is_enabled_before_and_after_reduction() {
    let grammar = GrammarBuilder::new("boundary")
        .token("a", "a")
        .external("unused")
        .external("end")
        .rule("root", vec!["prefix", "end"])
        .rule("prefix", vec!["a"])
        .start("root")
        .build();
    let table = build(&grammar).unwrap();
    let slot = 1;
    let column = table.symbol_to_index[&grammar.externals[slot].symbol_id];
    let mut seen = (0, 0);
    for (state, row) in table.action_table.iter().enumerate() {
        let live = match &row[column][..] {
            [Action::Shift(_)] => {
                seen.0 += 1;
                true
            }
            [Action::Reduce(_)] => {
                seen.1 += 1;
                true
            }
            [] => false,
            cell => panic!("unexpected external action {cell:?}"),
        };
        assert_eq!(
            table.external_scanner_states[state],
            [false, live],
            "state {state} {:?}",
            row[column]
        );
        assert_eq!(
            table.lex_modes[state].external_lex_state,
            if live { 2 } else { 0 },
            "state {state}"
        );
    }
    assert_eq!(seen, (1, 1));
}

fn scanner_grammar(count: usize) -> Grammar {
    let mut builder = GrammarBuilder::new("mask");
    for slot in 0..count {
        builder = builder.external(&format!("external_{slot}"));
    }
    builder
        .rule("root", vec![&format!("external_{}", count - 1)])
        .start("root")
        .build()
}

#[test]
fn public_automaton_checks_the_last_scanner_slot() {
    let good = build(&scanner_grammar(16)).unwrap();
    assert_eq!(good.lex_modes[0].external_lex_state, 0x8000);

    // One slot more does not fit in a mask. The rows still name the slot.
    let wide = build(&scanner_grammar(17)).unwrap();
    for (mode, row) in wide.lex_modes.iter().zip(&wide.external_scanner_states) {
        assert_eq!(row.len(), 17);
        assert_eq!(mode.external_lex_state != 0, row.contains(&true));
    }
    assert!(wide.external_scanner_states[0][16]);

    let mut excessive = scanner_grammar(1);
    let sets = FirstFollowSets::compute(&excessive).unwrap();
    excessive.externals = vec![excessive.externals[0].clone(); 65_535];
    let Err(GLRError::StateMachine(message)) = build_lr1_automaton(&excessive, &sets) else {
        panic!("accepted more scanner slots than a result can name")
    };
    assert!(
        message.contains("65535 external scanner slots") && message.contains("65534"),
        "{message}"
    );
}

#[test]
fn public_mode_helpers_number_the_slot_sets_of_wide_grammars() {
    let row = vec![vec![Action::Shift(StateId(0))]];
    let mut flags = vec![false; 16];
    flags[15] = true;
    for assign in [
        build_lex_modes_from_shiftable_terminals,
        build_lex_modes_from_usable_lookahead,
    ] {
        let modes = assign(std::slice::from_ref(&row), std::slice::from_ref(&flags));
        assert_eq!(modes.len(), 1);
        assert_eq!(modes[0].external_lex_state, 0x8000);
        let set = |slots: &[usize]| (0..17).map(|slot| slots.contains(&slot)).collect();
        let rows: Vec<Vec<bool>> = vec![set(&[16]), set(&[]), set(&[0]), set(&[16])];
        let modes = assign(&vec![row.clone(); rows.len()], &rows);
        let numbers: Vec<_> = modes.iter().map(|mode| mode.external_lex_state).collect();
        assert_eq!(numbers, [1, 0, 2, 1]);
    }
}
