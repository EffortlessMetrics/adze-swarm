//! An executable terminal must have its own terminal column (#1059).
use adze_glr_core::{
    FirstFollowSets, GLRError, build_lr1_automaton, lib_v2::build_lr1_automaton_v2,
};
use adze_ir::{ExternalToken, Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};

fn add(g: &mut Grammar, lhs: u16, rhs: Vec<Symbol>) {
    g.add_rule(Rule {
        lhs: SymbolId(lhs),
        rhs,
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(lhs),
    });
}

fn token(name: &str) -> Token {
    Token {
        name: name.into(),
        pattern: TokenPattern::String(name.into()),
        fragile: false,
    }
}

fn grammar(reference: Symbol) -> Grammar {
    let mut g = Grammar::new("executable_categories".into());
    g.tokens.insert(SymbolId(2), token("label"));
    g.tokens.insert(SymbolId(3), token("x"));
    g.set_start_symbol(SymbolId(1));
    add(&mut g, 1, vec![reference]);
    add(&mut g, 2, vec![Symbol::Terminal(SymbolId(3))]);
    g
}

fn refused<T>(result: Result<T, GLRError>, detail: &str) {
    let Err(error) = result else {
        panic!("accepted an invalid symbol: {detail}");
    };
    let message = error.to_string();
    assert!(
        matches!(error, GLRError::InvalidSymbolState { .. }),
        "{message}"
    );
    for expected in ["executable_categories", "rule 1", detail] {
        assert!(
            message.contains(expected),
            "missing {expected} in {message}"
        );
    }
}

fn external(id: u16) -> ExternalToken {
    ExternalToken {
        name: format!("scanner_{id}"),
        symbol_id: SymbolId(id),
    }
}

#[test]
fn undeclared_external_cannot_shift_on_synthetic_eof() {
    let ff = FirstFollowSets::compute(&grammar(Symbol::Terminal(SymbolId(3)))).unwrap();
    for id in [3, 4] {
        let mut g = grammar(Symbol::External(SymbolId(id)));
        let before = g.clone();
        let detail = format!("symbol {id}");
        refused(FirstFollowSets::compute_normalized(&mut g), &detail);
        assert_eq!(g, before);
        refused(build_lr1_automaton(&g, &ff), &detail);
        refused(build_lr1_automaton_v2(&g, &ff), &detail);
    }
}

#[test]
fn an_extra_cannot_make_eof_a_self_loop() {
    let mut g = grammar(Symbol::Terminal(SymbolId(3)));
    let ff = FirstFollowSets::compute(&g).unwrap();
    for id in [4, 0] {
        g.extras = vec![SymbolId(id)];
        for error in [
            FirstFollowSets::compute(&g).unwrap_err(),
            build_lr1_automaton(&g, &ff).unwrap_err(),
            build_lr1_automaton_v2(&g, &ff).unwrap_err(),
        ] {
            assert!(
                matches!(&error, GLRError::InvalidSymbolState { operation }
                if operation.contains("extra") && operation.contains(&format!("symbol {id}"))),
                "{error}"
            );
        }
    }
}

#[test]
fn wrappers_rhs_only_terminals_and_scanner_extras_keep_their_slots() {
    let mut g = grammar(Symbol::NonTerminal(SymbolId(2)));
    g.tokens.shift_remove(&SymbolId(3));
    g.externals.push(external(4));
    g.extras = vec![SymbolId(2), SymbolId(3), SymbolId(4)];
    let ff = FirstFollowSets::compute(&g).unwrap();
    for table in [
        build_lr1_automaton(&g, &ff).unwrap(),
        build_lr1_automaton_v2(&g, &ff).unwrap(),
    ] {
        assert!(!table.is_terminal(SymbolId(2)));
        assert!(table.is_terminal(SymbolId(3)));
        assert!(table.is_terminal(SymbolId(4)));
    }
}

#[test]
fn a_scanner_mask_cannot_have_two_slots_for_one_column() {
    let mut g = grammar(Symbol::External(SymbolId(3)));
    g.externals.push(external(3));
    let ff = FirstFollowSets::compute(&g).unwrap();
    g.externals.push(ExternalToken {
        name: "also_x".into(),
        symbol_id: SymbolId(3),
    });
    for error in [
        FirstFollowSets::compute(&g).unwrap_err(),
        build_lr1_automaton(&g, &ff).unwrap_err(),
        build_lr1_automaton_v2(&g, &ff).unwrap_err(),
    ] {
        assert!(
            matches!(&error, GLRError::InvalidSymbolState { operation }
            if operation.contains("external") && operation.contains("symbol 3")),
            "{error}"
        );
    }
}

#[test]
fn an_empty_bucket_cannot_hide_a_valid_terminal() {
    let mut g = grammar(Symbol::Terminal(SymbolId(3)));
    g.rules.entry(SymbolId(3)).or_default();
    let ff = FirstFollowSets::compute(&g).unwrap();
    for table in [
        build_lr1_automaton(&g, &ff).unwrap(),
        build_lr1_automaton_v2(&g, &ff).unwrap(),
    ] {
        assert!(table.is_terminal(SymbolId(3)));
        assert!(!table.nonterminal_to_index.contains_key(&SymbolId(3)));
        adze_glr_core::Driver::new(&table)
            .parse_tokens([(3, 0, 1)])
            .unwrap();
    }
}

#[test]
fn token_only_nonterminal_keeps_the_typed_error_at_both_table_builders() {
    let ff = FirstFollowSets::compute(&grammar(Symbol::NonTerminal(SymbolId(2)))).unwrap();
    for scanner in [false, true] {
        let mut g = grammar(Symbol::NonTerminal(SymbolId(3)));
        if scanner {
            g.tokens.shift_remove(&SymbolId(3));
            g.externals.push(external(3));
        }
        for error in [
            FirstFollowSets::compute(&g).unwrap_err(),
            build_lr1_automaton(&g, &ff).unwrap_err(),
            build_lr1_automaton_v2(&g, &ff).unwrap_err(),
        ] {
            assert!(
                matches!(&error, GLRError::GrammarError(adze_ir::GrammarError::SymbolCategoryMismatch {
                symbol: SymbolId(3), referencing_rule: SymbolId(1), referenced_as: "nonterminal", defined_as,
            }) if *defined_as == if scanner { "external token" } else { "token" }),
                "{error}"
            );
        }
    }
}

#[test]
fn one_input_column_retains_both_suffixes_in_either_order() {
    for reverse in [false, true] {
        let mut g = Grammar::new("mixed_scanner".into());
        g.set_start_symbol(SymbolId(1));
        g.tokens.insert(SymbolId(3), token("x"));
        g.tokens.insert(SymbolId(4), token("a"));
        g.tokens.insert(SymbolId(5), token("b"));
        g.externals.push(external(3));
        let mut alternatives = [
            vec![Symbol::Terminal(SymbolId(3)), Symbol::Terminal(SymbolId(4))],
            vec![Symbol::External(SymbolId(3)), Symbol::Terminal(SymbolId(5))],
        ];
        if reverse {
            alternatives.reverse();
        }
        for rhs in alternatives {
            add(&mut g, 1, rhs);
        }
        let ff = FirstFollowSets::compute(&g).unwrap();
        assert_eq!(
            ff.follow(SymbolId(3)).unwrap().ones().collect::<Vec<_>>(),
            [4, 5]
        );
        assert_eq!(ff.follow(SymbolId(4)).unwrap().count_ones(..), 0);
        for table in [
            build_lr1_automaton(&g, &ff).unwrap(),
            build_lr1_automaton_v2(&g, &ff).unwrap(),
        ] {
            assert_eq!(table.external_token_count, 1);
            for tail in [4, 5] {
                let parsed = adze_glr_core::Driver::new(&table)
                    .parse_tokens([(3, 0, 1), (tail, 1, 2)])
                    .unwrap();
                let view = parsed.view();
                let &[root] = view.roots() else {
                    panic!("expected one root")
                };
                let &[first, second] = view.best_children(root) else {
                    panic!("expected two terminals")
                };
                assert_eq!([view.kind(first), view.kind(second)], [3, tail]);
                assert_eq!((view.span(root).start, view.span(root).end), (0, 2));
            }
        }
    }
}

#[test]
fn a_same_name_scanner_does_not_take_a_rule_column() {
    for early in [true, false] {
        let mut b = adze_ir::builder::GrammarBuilder::new("collision").token("b", "b");
        if early {
            b = b.external("a");
        }
        b = b.rule("root", vec!["a"]).rule("a", vec!["b"]);
        if !early {
            b = b.external("a");
        }
        let g = b.start("root").try_build().unwrap();
        let a = g.find_symbol_by_name("a").unwrap();
        let input = g.externals[0].symbol_id;
        let ff = FirstFollowSets::compute(&g).unwrap();
        for table in [
            build_lr1_automaton(&g, &ff).unwrap(),
            build_lr1_automaton_v2(&g, &ff).unwrap(),
        ] {
            assert!(!table.is_terminal(a));
            assert!(table.is_terminal(input));
            assert!(
                table
                    .external_scanner_states
                    .iter()
                    .all(|row| row == &[false])
            );
            let parsed = adze_glr_core::Driver::new(&table)
                .parse_tokens([(1, 0, 1)])
                .unwrap();
            let view = parsed.view();
            let &[root] = view.roots() else {
                panic!("expected one root")
            };
            let &[rule] = view.best_children(root) else {
                panic!("expected explicit rule")
            };
            assert_eq!(view.kind(rule), u32::from(a.0));
        }
    }
}

#[test]
fn direct_item_goto_is_the_same_for_both_input_spellings() {
    use adze_glr_core::{ItemSet, LRItem, RuleId, StateId};
    let mut g = grammar(Symbol::External(SymbolId(3)));
    g.externals.push(external(3));
    let ff = FirstFollowSets::compute(&g).unwrap();
    let mut state = ItemSet::new(StateId(0));
    state.add_item(LRItem::new(RuleId(0), 0, SymbolId(0)));
    state.add_item(LRItem::new(RuleId(1), 0, SymbolId(0)));
    let next = state.goto(&Symbol::Terminal(SymbolId(3)), &g, &ff);
    assert_eq!(next, state.goto(&Symbol::External(SymbolId(3)), &g, &ff));
    assert_eq!(next.items.len(), 2);
    assert!(next.items.iter().all(|i| i.position == 1));
}

#[test]
fn a_missing_rule_cannot_be_aliased_to_a_synthetic_symbol() {
    for id in [4, 5] {
        let g = grammar(Symbol::NonTerminal(SymbolId(id)));
        let detail = format!("symbol {id}");
        let ff = FirstFollowSets::compute(&g).unwrap();
        assert!(ff.first(SymbolId(1)).unwrap().ones().next().is_none());
        refused(build_lr1_automaton(&g, &ff), &detail);
        refused(build_lr1_automaton_v2(&g, &ff), &detail);
    }
}

fn root_and_child(g: &Grammar, child: u16) {
    let ff = FirstFollowSets::compute(g).unwrap();
    assert!(ff.follow(SymbolId(1)).unwrap().contains(0));
    for table in [
        build_lr1_automaton(g, &ff).unwrap(),
        build_lr1_automaton_v2(g, &ff).unwrap(),
    ] {
        assert_eq!(table.start_symbol, SymbolId(1));
        assert!(!table.nonterminal_to_index.contains_key(&SymbolId(5)));
        let parsed = adze_glr_core::Driver::new(&table)
            .parse_tokens([(3, 0, 1)])
            .unwrap();
        let view = parsed.view();
        let &[root] = view.roots() else {
            panic!("expected one root")
        };
        assert_eq!(view.kind(root), 1);
        let &[inner] = view.best_children(root) else {
            panic!("expected one child")
        };
        assert_eq!(view.kind(inner), u32::from(child));
        assert_eq!((view.span(root).start, view.span(root).end), (0, 1));
    }
}

#[test]
fn normalized_named_bucket_cannot_claim_a_synthetic_symbol() {
    let mut g = grammar(Symbol::Terminal(SymbolId(3)));
    g.rules.shift_insert(0, SymbolId(5), vec![]);
    g.rule_names.insert(SymbolId(5), "unused".into());
    FirstFollowSets::compute_normalized(&mut g).unwrap();
    root_and_child(&g, 3);
    let once = g.clone();
    g.try_normalize().unwrap();
    assert_eq!(g, once);
}

#[test]
fn unused_named_empty_bucket_reserves_an_id_without_a_column() {
    let mut g = grammar(Symbol::Terminal(SymbolId(3)));
    g.rules.shift_insert(0, SymbolId(5), vec![]);
    g.rule_names.insert(SymbolId(5), "unused".into());
    root_and_child(&g, 3);
    g.rules[&SymbolId(1)][0].rhs = vec![Symbol::NonTerminal(SymbolId(5))];
    let ff = FirstFollowSets::compute(&g).unwrap();
    refused(build_lr1_automaton(&g, &ff), "symbol 5");
    refused(build_lr1_automaton_v2(&g, &ff), "symbol 5");
}

#[test]
fn an_empty_bucket_cannot_reorder_synthetic_start_reductions() {
    let mut g = grammar(Symbol::Terminal(SymbolId(3)));
    g.rules.shift_insert(0, SymbolId(5), vec![]);
    root_and_child(&g, 3);
}

#[test]
fn a_misplaced_rule_cannot_be_replaced_by_the_synthetic_start() {
    let mut g = grammar(Symbol::NonTerminal(SymbolId(2)));
    let misplaced = g.rules.shift_remove(&SymbolId(2)).unwrap();
    g.rules.shift_insert(0, SymbolId(5), misplaced);
    root_and_child(&g, 2);
}

#[test]
fn legacy_start_uses_the_first_actual_lhs_after_empty_buckets() {
    let mut g = grammar(Symbol::Terminal(SymbolId(3)));
    g.start_symbol = None;
    g.rules.shift_insert(0, SymbolId(3), vec![]);
    root_and_child(&g, 3);
}

#[test]
fn terminal_and_rule_metadata_follow_actual_owners() {
    let mut g = grammar(Symbol::NonTerminal(SymbolId(2)));
    g.rules.entry(SymbolId(3)).or_default();
    let misplaced = g.rules.shift_remove(&SymbolId(2)).unwrap();
    g.rules.shift_insert(0, SymbolId(8), misplaced);
    let ff = FirstFollowSets::compute(&g).unwrap();
    for table in [
        build_lr1_automaton(&g, &ff).unwrap(),
        build_lr1_automaton_v2(&g, &ff).unwrap(),
    ] {
        let metadata: Vec<_> = table
            .symbol_metadata
            .iter()
            .filter(|m| m.symbol_id != table.eof_symbol)
            .map(|m| (m.symbol_id.0, m.name.as_str(), m.is_terminal))
            .collect();
        assert_eq!(
            metadata,
            [(3, "x", true), (2, "rule_2", false), (1, "rule_1", false)]
        );
    }
}

#[test]
fn a_disjoint_rule_and_its_external_column_are_required() {
    let mut g = grammar(Symbol::NonTerminal(SymbolId(2)));
    g.externals.push(ExternalToken {
        name: "shadow".into(),
        symbol_id: SymbolId(2),
    });
    let error = FirstFollowSets::compute(&g).expect_err("input and goto cannot share a column");
    assert!(
        matches!(&error, GLRError::InvalidSymbolState { operation } if operation.contains("symbol 2") && operation.contains("external"))
    );
}

#[test]
fn registered_zero_remains_input_in_first_follow_and_the_canonical_table() {
    use Symbol::{External, NonTerminal as N, Terminal as T};
    let (input, root, child, a) = (SymbolId(0), SymbolId(1), SymbolId(2), SymbolId(3));
    for scanner in [false, true] {
        let mut g = Grammar::new("registered_zero".into());
        g.set_start_symbol(root);
        g.tokens.insert(a, token("a"));
        let zero = if scanner {
            g.externals.push(external(0));
            External(input)
        } else {
            g.tokens.insert(input, token("x"));
            T(input)
        };
        add(&mut g, 1, vec![N(child)]);
        add(&mut g, 1, vec![N(child), zero.clone()]);
        add(&mut g, 2, vec![T(a)]);
        // A third rule has only zero in FIRST and an ordinary suffix
        // requires a follow row containing zero but no end marker.
        add(&mut g, 4, vec![zero.clone()]);
        add(&mut g, 5, vec![N(SymbolId(4)), zero]);
        let ff = FirstFollowSets::compute_normalized(&mut g).unwrap();
        let root_follow = ff.follow(root).unwrap();
        let end = root_follow.len() - 1;
        assert!(end > 5);
        assert_eq!(root_follow.ones().collect::<Vec<_>>(), [end]);
        assert_eq!(
            ff.follow(child).unwrap().ones().collect::<Vec<_>>(),
            [0, end]
        );
        let only = SymbolId(4);
        assert_eq!(ff.first(only).unwrap().ones().collect::<Vec<_>>(), [0]);
        assert_eq!(ff.follow(only).unwrap().ones().collect::<Vec<_>>(), [0]);

        let table = build_lr1_automaton(&g, &ff).unwrap();
        assert_ne!(table.eof_symbol, input);
        assert_eq!(table.symbol_to_index[&table.eof_symbol], 0);
        assert_ne!(table.symbol_to_index[&input], 0);
        for tokens in [vec![(3, 0, 1)], vec![(3, 0, 1), (0, 1, 2)]] {
            adze_glr_core::Driver::new(&table)
                .parse_tokens(tokens)
                .unwrap();
        }
        // The v2 adapter assigns *symbol* zero to EOF. That older
        // encoding cannot represent a public token or scanner at zero.
        assert!(
            matches!(build_lr1_automaton_v2(&g, &ff), Err(GLRError::StateMachine(msg)) if msg.contains("reserve symbol 0"))
        );
    }
}

#[test]
fn registered_zero_keeps_an_end_marker_above_the_largest_symbol() {
    let root = SymbolId(u16::MAX);
    let mut g = Grammar::new("max_follow".into());
    g.tokens.insert(SymbolId(0), token("x"));
    g.set_start_symbol(root);
    add(&mut g, u16::MAX, vec![Symbol::Terminal(SymbolId(0))]);
    let ff = FirstFollowSets::compute(&g).unwrap();
    assert_eq!(ff.first(root).unwrap().ones().collect::<Vec<_>>(), [0]);
    assert_eq!(
        ff.follow(root).unwrap().ones().collect::<Vec<_>>(),
        [usize::from(u16::MAX) + 1]
    );
}

#[test]
fn terminal_spelling_of_scanner_zero_propagates_the_end_marker() {
    let mut g = Grammar::new("mixed_zero".into());
    g.set_start_symbol(SymbolId(1));
    g.tokens.insert(SymbolId(5), token("b"));
    g.externals.push(external(0));
    add(&mut g, 1, vec![Symbol::Terminal(SymbolId(0))]);
    add(
        &mut g,
        1,
        vec![Symbol::External(SymbolId(0)), Symbol::Terminal(SymbolId(5))],
    );
    for ff in [
        FirstFollowSets::compute(&g).unwrap(),
        FirstFollowSets::compute_normalized(&mut g).unwrap(),
    ] {
        let row = ff.follow(SymbolId(0)).unwrap();
        assert_eq!(row.ones().collect::<Vec<_>>(), [5, row.len() - 1]);
        assert_eq!(
            ff.first(SymbolId(1)).unwrap().ones().collect::<Vec<_>>(),
            [0]
        );
    }
}

#[test]
fn a_rule_at_zero_is_not_an_undeclared_end_marker() {
    let mut g = grammar(Symbol::Terminal(SymbolId(0)));
    add(&mut g, 0, vec![Symbol::Terminal(SymbolId(3))]);
    let before = g.clone();
    let ff = FirstFollowSets::compute(&grammar(Symbol::NonTerminal(SymbolId(2)))).unwrap();
    for error in [
        FirstFollowSets::compute(&g).unwrap_err(),
        FirstFollowSets::compute_normalized(&mut g).unwrap_err(),
        build_lr1_automaton(&g, &ff).unwrap_err(),
        build_lr1_automaton_v2(&g, &ff).unwrap_err(),
    ] {
        assert!(
            matches!(
                &error,
                GLRError::GrammarError(adze_ir::GrammarError::SymbolCategoryMismatch {
                    symbol: SymbolId(0),
                    referencing_rule: SymbolId(1),
                    referenced_as: "terminal",
                    defined_as: "rule",
                })
            ),
            "{error}"
        );
    }
    assert_eq!(g, before);
}

#[test]
fn registered_zero_does_not_authorize_a_rule_input_collision() {
    let mut g = grammar(Symbol::Terminal(SymbolId(0)));
    g.tokens.insert(SymbolId(0), token("x"));
    add(&mut g, 0, vec![Symbol::Terminal(SymbolId(3))]);
    refused(FirstFollowSets::compute(&g), "symbol 0");
}

#[test]
fn zero_start_without_a_zero_input_keeps_the_legacy_follow_bit() {
    let mut g = Grammar::new("zero_owner".into());
    g.tokens.insert(SymbolId(3), token("x"));
    g.set_start_symbol(SymbolId(0));
    add(&mut g, 0, vec![Symbol::Terminal(SymbolId(3))]);
    let ff = FirstFollowSets::compute(&g).unwrap();
    assert_eq!(
        ff.follow(SymbolId(0)).unwrap().ones().collect::<Vec<_>>(),
        [0]
    );
}

#[test]
fn rule_only_mismatches_keep_the_existing_typed_grammar_error() {
    let mut g = grammar(Symbol::Terminal(SymbolId(2)));
    g.tokens.shift_remove(&SymbolId(2));
    assert!(matches!(
        FirstFollowSets::compute(&g),
        Err(GLRError::GrammarError(
            adze_ir::GrammarError::SymbolCategoryMismatch {
                symbol: SymbolId(2),
                referencing_rule: SymbolId(1),
                referenced_as: "terminal",
                defined_as: "rule",
            }
        ))
    ));
}

#[test]
fn a_rule_owner_cannot_supply_a_terminal_column() {
    let g = grammar(Symbol::Terminal(SymbolId(2)));
    refused(FirstFollowSets::compute(&g), "symbol 2");
}

#[test]
fn a_reserved_eof_bit_cannot_be_input() {
    for symbol in [Symbol::Terminal(SymbolId(0)), Symbol::External(SymbolId(0))] {
        refused(FirstFollowSets::compute(&grammar(symbol)), "EOF");
    }
}

#[test]
fn admission_precedes_helper_expansion_and_is_atomic() {
    let mut g = grammar(Symbol::Optional(Box::new(Symbol::Choice(vec![
        Symbol::Terminal(SymbolId(3)),
        Symbol::RepeatOne(Box::new(Symbol::Sequence(vec![Symbol::Repeat(Box::new(
            Symbol::Terminal(SymbolId(2)),
        ))]))),
    ]))));
    let before = g.clone();
    let result = FirstFollowSets::compute_normalized(&mut g);
    assert_eq!(
        g, before,
        "compiler admission cannot leave helper rules behind"
    );
    refused(result, "symbol 2");
}

#[test]
fn table_construction_rechecks_the_actual_grammar() {
    let ff = FirstFollowSets::compute(&grammar(Symbol::NonTerminal(SymbolId(2)))).unwrap();
    for (symbol, detail) in [
        (Symbol::Terminal(SymbolId(2)), "symbol 2"),
        (Symbol::Terminal(SymbolId(0)), "EOF"),
    ] {
        let g = grammar(symbol);
        refused(build_lr1_automaton(&g, &ff), detail);
        refused(build_lr1_automaton_v2(&g, &ff), detail);
    }
}

#[test]
fn unused_token_metadata_does_not_change_a_rule_reference() {
    let mut g = grammar(Symbol::NonTerminal(SymbolId(2)));
    let ff = FirstFollowSets::compute_normalized(&mut g).unwrap();
    assert!(ff.first(SymbolId(1)).unwrap().contains(3));
    let table = build_lr1_automaton(&g, &ff).unwrap();
    assert!(!table.is_terminal(SymbolId(2)));
    assert!(table.is_terminal(SymbolId(3)));
}

#[test]
fn token_metadata_may_identify_an_external_scanner_token() {
    let mut g = grammar(Symbol::External(SymbolId(3)));
    g.externals.push(ExternalToken {
        name: "x".into(),
        symbol_id: SymbolId(3),
    });
    let ff = FirstFollowSets::compute_normalized(&mut g).unwrap();
    assert!(ff.first(SymbolId(1)).unwrap().contains(3));
    let table = build_lr1_automaton(&g, &ff).unwrap();
    assert!(table.is_terminal(SymbolId(3)));
}
