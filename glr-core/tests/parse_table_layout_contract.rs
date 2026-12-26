//! Keep symbol IDs, ACTION columns and GOTO columns distinct across layouts.
use adze_glr_core::{FirstFollowSets, GLRError, build_lr1_automaton};
use adze_ir::{Grammar, ProductionId, Rule, RuleId, StateId, Symbol, SymbolId};

fn add(g: &mut Grammar, lhs: u16, rhs: Vec<Symbol>) {
    g.add_rule(Rule {
        lhs: SymbolId(lhs),
        rhs,
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(701),
    });
}

#[test]
fn test_v2_adapter_accepts_a_complete_start_production() {
    use adze_glr_core::{Action, lib_v2::build_lr1_automaton_v2};
    use adze_ir::builder::GrammarBuilder;
    let grammar = GrammarBuilder::new("v2_accept")
        .token("TOKEN", "a")
        .rule("root", vec!["TOKEN"])
        .start("root")
        .build();
    let ff = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton_v2(&grammar, &ff).unwrap();
    let start = table.initial_state;
    let eof = SymbolId(0);
    assert_eq!(table.eof(), eof);
    let [Action::Shift(next)] = table.actions(start, *grammar.tokens.keys().next().unwrap()) else {
        panic!("missing terminal shift");
    };
    assert_eq!(table.actions(*next, eof), [Action::Reduce(RuleId(0))]);
    let end = table.goto(start, grammar.start_symbol().unwrap()).unwrap();
    assert_eq!(table.actions(end, eof), [Action::Accept]);
    let terminal = grammar.tokens.keys().next().unwrap().0;
    let forest = adze_glr_core::Driver::new(&table)
        .parse_tokens([(u32::from(terminal), 0, 1)])
        .unwrap();
    let view = forest.view();
    let [root] = view.roots() else {
        panic!("expected one accepted root")
    };
    assert_eq!(
        view.kind(*root),
        u32::from(grammar.start_symbol().unwrap().0)
    );
    assert_eq!(view.span(*root), adze_glr_core::Span { start: 0, end: 1 });
    assert_eq!(table.valid_symbols(start), [true]);
    assert_eq!(table.valid_symbols_mask(end), [false]);
    assert_eq!(table.valid_symbols(end), [false]);
}

fn interleaved_symbol_table() -> adze_glr_core::ParseTable {
    let mut g = Grammar::new("interleaved".to_owned());
    add(&mut g, 1, vec![Symbol::NonTerminal(SymbolId(2))]);
    add(&mut g, 2, vec![Symbol::Terminal(SymbolId(3))]);
    g.set_start_symbol(SymbolId(1));
    let ff = FirstFollowSets::compute(&g).unwrap();
    build_lr1_automaton(&g, &ff).unwrap()
}

#[test]
fn test_classification_uses_mapped_columns_for_interleaved_symbols() {
    let table = interleaved_symbol_table();
    assert!(!table.is_terminal(SymbolId(1)));
    assert!(!table.is_terminal(SymbolId(2)));
    assert!(table.is_terminal(SymbolId(3)));
    assert!(table.is_terminal(table.eof()));
    assert!(!table.is_terminal(SymbolId(0)));
    table.validate().unwrap();
}

#[test]
fn test_v2_builder_keeps_real_tokens_inside_the_terminal_band() {
    use adze_glr_core::{lib_v2::build_lr1_automaton_v2, sanity_check_tables};
    let table = interleaved_symbol_table();
    let g = table.grammar();
    let ff = FirstFollowSets::compute(g).unwrap();
    let v2 = build_lr1_automaton_v2(g, &ff).unwrap();
    assert_eq!(v2.token_count, 1);
    assert_eq!(v2.index_to_symbol.first(), Some(&SymbolId(3)));
    assert!(v2.is_terminal(SymbolId(3)));
    assert!(v2.is_terminal(v2.eof()));
    assert!(!v2.is_terminal(SymbolId(1)));
    sanity_check_tables(&v2).unwrap();
}

#[test]
fn test_v2_builder_rejects_a_real_symbol_using_the_eof_id() {
    use adze_glr_core::lib_v2::build_lr1_automaton_v2;
    let mut g = Grammar::new("v2_collision".into());
    // Register the input so canonical analysis can distinguish public zero
    // from FOLLOW EOF. Only the v2 adapter reserves the symbol itself.
    g.tokens.insert(
        SymbolId(0),
        adze_ir::Token {
            name: "x".into(),
            pattern: adze_ir::TokenPattern::String("x".into()),
            fragile: false,
        },
    );
    add(&mut g, 1, vec![Symbol::Terminal(SymbolId(0))]);
    g.set_start_symbol(SymbolId(1));
    let ff = FirstFollowSets::compute(&g).unwrap();
    assert!(
        matches!(build_lr1_automaton_v2(&g, &ff), Err(GLRError::StateMachine(msg)) if msg.contains("reserve symbol 0"))
    );
}

#[test]
fn test_direct_goto_detection_keeps_declared_layout_when_columns_overlap() {
    use adze_glr_core::GotoIndexing;
    // With column 0 reserved for EOF, S has mapped column 2, the same
    // number as A's direct ID. Both probes find real but distinct edges.
    let mapped = interleaved_symbol_table();
    let direct = mapped
        .clone()
        .remap_goto_to_direct_symbol_id()
        .with_detected_goto_indexing();
    assert_eq!(direct.goto_indexing, GotoIndexing::DirectSymbolId);
    for id in [SymbolId(1), SymbolId(2)] {
        assert_eq!(direct.goto(StateId(0), id), mapped.goto(StateId(0), id));
    }
}

#[test]
fn test_sanity_check_respects_direct_and_mapped_goto_layouts() {
    use adze_glr_core::sanity_check_tables;
    let table = interleaved_symbol_table();
    sanity_check_tables(&table).unwrap();
    let mut direct = table.remap_goto_to_direct_symbol_id();
    sanity_check_tables(&direct).unwrap();
    direct.goto_table[0][2] = StateId(u16::MAX);
    assert!(sanity_check_tables(&direct).is_err());
}

#[test]
fn test_sanity_check_classifies_sparse_extra_tokens_by_column() {
    use adze_glr_core::sanity_check_tables;

    let mut table = interleaved_symbol_table();
    table.extras.push(SymbolId(3));
    table.validate().unwrap();
    sanity_check_tables(&table).unwrap();
    table.extras.push(SymbolId(1));
    assert!(sanity_check_tables(&table).is_err());
}

#[test]
fn test_explicit_errors_and_recovery_do_not_admit_a_lookahead() {
    use adze_glr_core::Action::{Error, Fork, Recover, Shift};
    let mut table = interleaved_symbol_table();
    let s = table.initial_state;
    let row = &mut table.action_table[usize::from(s.0)];
    row[0] = vec![Fork(vec![Error, Fork(vec![Recover])])];
    row[1] = vec![Error, Fork(vec![Shift(StateId(1))])];
    assert_eq!(table.valid_symbols(s), [false, true]);
    assert_eq!(table.valid_symbols_mask(s), [false, true]);
}

#[test]
fn test_sanity_accepts_an_eof_fork_only_with_a_real_accept_branch() {
    use adze_glr_core::{Action, sanity_check_tables};
    let mut table = interleaved_symbol_table();
    let eof = table.symbol_to_index[&table.eof()];
    let target = table
        .goto(table.initial_state, table.start_symbol())
        .unwrap();
    let index = usize::from(target.0);
    assert_eq!(table.action_table[index][eof], [Action::Accept]);
    table.action_table[index][eof] = vec![Action::Fork(vec![
        Action::Reduce(RuleId(0)),
        Action::Fork(vec![Action::Error, Action::Accept]),
    ])];
    sanity_check_tables(&table).unwrap();
    table.action_table[index][eof] = vec![Action::Fork(vec![
        Action::Reduce(RuleId(0)),
        Action::Recover,
    ])];
    assert!(sanity_check_tables(&table).is_err());
}

#[test]
fn test_v2_nullable_start_and_sparse_external_both_reach_accept() {
    use adze_glr_core::{
        Action, Driver, Span, lib_v2::build_lr1_automaton_v2, sanity_check_tables,
    };
    let mut grammar = Grammar::new("nullable_external".into());
    let terminal = SymbolId(91);
    let start = SymbolId(5);
    grammar.externals.push(adze_ir::ExternalToken {
        name: "indent".into(),
        symbol_id: terminal,
    });
    add(&mut grammar, start.0, vec![Symbol::Epsilon]);
    add(&mut grammar, start.0, vec![Symbol::External(terminal)]);
    grammar.set_start_symbol(start);
    let ff = FirstFollowSets::compute(&grammar).unwrap();
    for build in [build_lr1_automaton, build_lr1_automaton_v2] {
        let table = build(&grammar, &ff).unwrap();
        table.validate().unwrap();
        sanity_check_tables(&table).unwrap();
        let initial = table.initial_state;
        let column = table.symbol_to_index[&terminal];
        assert_eq!(table.external_token_count, 1);
        assert!(table.is_terminal(terminal));
        assert!(table.valid_symbols_mask(initial)[column]);
        assert_eq!(
            table.external_scanner_states[usize::from(initial.0)],
            [true]
        );
        assert!(matches!(
            table.actions(initial, terminal),
            [Action::Shift(_)]
        ));
        assert_eq!(
            table.actions(initial, table.eof()),
            [Action::Reduce(RuleId(0))]
        );
        for tokens in [vec![], vec![(u32::from(terminal.0), 0, 2)]] {
            let end = if tokens.is_empty() { 0 } else { 2 };
            let forest = Driver::new(&table).parse_tokens(tokens).unwrap();
            let view = forest.view();
            let [root] = view.roots() else {
                panic!("expected one accepted root");
            };
            assert_eq!(view.kind(*root), u32::from(start.0));
            assert_eq!(view.span(*root), Span { start: 0, end });
        }
    }
}
