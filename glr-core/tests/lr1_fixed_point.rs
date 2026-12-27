//! Independent, deliberately small fixed-point oracle for canonical LR(1).
//! It rescans the complete set on every round, builds each GOTO separately and
//! compares closed sets linearly. It never calls the production closure or GOTO.

use adze_glr_core::lib_v2::build_lr1_automaton_v2;
use adze_glr_core::{
    Action, FirstFollowSets, GLRError, ItemSetCollection, LRItem, build_lr1_automaton,
};
use adze_ir::Symbol::{Epsilon, External, NonTerminal, Optional, Terminal};
use adze_ir::{
    ExternalToken, Grammar, ProductionId, Rule, RuleId, StateId, Symbol, SymbolId, Token,
    TokenPattern,
};
use std::collections::BTreeSet;

type Items = BTreeSet<LRItem>;

fn term(i: u16) -> Symbol {
    Terminal(SymbolId(i))
}
fn nt(i: u16) -> Symbol {
    NonTerminal(SymbolId(i))
}

fn base() -> Grammar {
    let mut g = Grammar::new("reference".into());
    for id in 1..=5 {
        g.tokens.insert(
            SymbolId(id),
            Token {
                name: format!("t{id}"),
                pattern: TokenPattern::String(id.to_string()),
                fragile: false,
            },
        );
    }
    g.externals.push(ExternalToken {
        name: "newline".into(),
        symbol_id: SymbolId(90),
    });
    g.set_start_symbol(SymbolId(10));
    g
}

fn add(g: &mut Grammar, lhs: u16, rhs: Vec<Symbol>) {
    // Distinct alternatives deliberately share a sparse production slot.
    g.add_rule(Rule {
        lhs: SymbolId(lhs),
        rhs,
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(701),
    });
}

fn close(g: &Grammar, ff: &FirstFollowSets, mut set: Items) -> Items {
    let rules: Vec<_> = g.all_rules().collect();
    loop {
        let before = set.clone();
        for parent in &before {
            let rhs = &rules[usize::from(parent.rule_id.0)].rhs;
            let Some(NonTerminal(lhs)) = rhs.get(parent.position) else {
                continue;
            };
            let mut tail = rhs[parent.position + 1..].to_vec();
            tail.push(Terminal(parent.lookahead));
            let first = ff.first_of_sequence(&tail).unwrap();
            for (id, _) in rules
                .iter()
                .enumerate()
                .filter(|(_, rule)| rule.lhs == *lhs)
            {
                for next in first.ones() {
                    set.insert(LRItem::new(RuleId(id as u16), 0, SymbolId(next as u16)));
                }
            }
        }
        if set == before {
            return set;
        }
    }
}

fn compare(g: &Grammar, start: u16, eof: u16, augmented: bool) {
    let ff = FirstFollowSets::compute(g).unwrap();
    let rules: Vec<_> = g.all_rules().collect();
    let seed = rules
        .iter()
        .enumerate()
        .filter(|(_, r)| r.lhs == SymbolId(start))
        .map(|(i, _)| LRItem::new(RuleId(i as u16), 0, SymbolId(eof)))
        .collect();
    let mut sets = vec![close(g, &ff, seed)];
    let mut edges = Vec::new();
    let mut classes = Vec::new();
    let mut index = 0;
    while index < sets.len() {
        let state = &sets[index];
        let next = |item: &LRItem| rules[usize::from(item.rule_id.0)].rhs.get(item.position);
        let symbols: BTreeSet<_> = state.iter().filter_map(next).collect();
        for sym in symbols {
            let (id, terminal) = match sym {
                Terminal(id) | External(id) => (*id, true),
                NonTerminal(id) => (*id, false),
                Epsilon => continue,
                _ => panic!("fixture must be normalized"),
            };
            let target = close(
                g,
                &ff,
                sets[index]
                    .iter()
                    .filter(|i| next(i) == Some(sym))
                    .map(|i| LRItem::new(i.rule_id, i.position + 1, i.lookahead))
                    .collect(),
            );
            let number = sets.iter().position(|s| *s == target).unwrap_or_else(|| {
                sets.push(target);
                sets.len() - 1
            });
            edges.push(((StateId(index as u16), id), StateId(number as u16)));
            if !classes.contains(&(id, terminal)) {
                classes.push((id, terminal));
            }
        }
        index += 1;
        assert!(sets.len() < 400, "bound the reference fixture");
    }

    let actual = if augmented {
        ItemSetCollection::build_canonical_collection_augmented(
            g,
            &ff,
            SymbolId(start),
            SymbolId(10),
            SymbolId(eof),
        )
    } else {
        ItemSetCollection::build_canonical_collection(g, &ff)
    };
    assert_eq!(actual.sets.len(), sets.len());
    for (i, (state, expected)) in actual.sets.iter().zip(&sets).enumerate() {
        assert_eq!(state.id, StateId(i as u16));
        assert_eq!(&state.items, expected, "state {i}");
    }
    assert_eq!(actual.goto_table.into_iter().collect::<Vec<_>>(), edges);
    assert_eq!(
        actual.symbol_is_terminal.into_iter().collect::<Vec<_>>(),
        classes
    );
}

#[test]
fn test_lr1_same_core_different_lookaheads_do_not_coalesce() {
    let mut g = base();
    for (a, b, c) in [(1, 11, 4), (2, 11, 5), (1, 12, 5), (2, 12, 4)] {
        add(&mut g, 10, vec![term(a), nt(b), term(c)]);
    }
    add(&mut g, 11, vec![term(3)]);
    add(&mut g, 12, vec![term(3)]);
    compare(&g, 10, 0, false);
    add(&mut g, 44, vec![nt(10)]);
    compare(&g, 44, u16::MAX, true);
}

#[test]
fn test_lr1_recursive_nullable_external_and_shared_rules_agree_with_reference() {
    for mask in 0..32 {
        let mut g = base();
        // The explicit start is intentionally not the first rule.
        add(&mut g, 11, vec![term(1)]);
        add(&mut g, 10, vec![nt(11), nt(12)]);
        add(&mut g, 10, vec![nt(12), term(2)]);
        add(&mut g, 12, vec![External(SymbolId(90))]);
        if mask & 1 != 0 {
            add(&mut g, 11, vec![]);
        }
        if mask & 2 != 0 {
            add(&mut g, 12, vec![]);
        }
        if mask & 4 != 0 {
            add(&mut g, 11, vec![nt(11), term(3)]);
        }
        if mask & 8 != 0 {
            add(&mut g, 12, vec![nt(11)]);
        }
        if mask & 16 != 0 {
            add(&mut g, 11, vec![term(4), nt(12)]);
        }
        compare(&g, 10, 0, false);
        add(&mut g, 44, vec![nt(10)]);
        compare(&g, 44, 99, true);
    }
}

#[test]
fn test_lr1_generated_grammars_agree_with_reference() {
    // A fixed sequence of small grammars with recursion, empty alternatives,
    // unproductive rules and lookaheads that arrive along several paths.
    let mut state = 0x2545_f491_u32;
    let mut below = |limit: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((state >> 16) % limit) as u16
    };
    for _ in 0..150 {
        let mut g = base();
        for lhs in 10..14 {
            for _ in 0..=below(2) {
                let rhs = (0..below(4))
                    .map(|_| match below(10) {
                        0..=4 => nt(10 + below(4)),
                        9 => External(SymbolId(90)),
                        _ => term(1 + below(3)),
                    })
                    .collect();
                add(&mut g, lhs, rhs);
            }
        }
        compare(&g, 10, 0, false);
        add(&mut g, 44, vec![nt(10)]);
        compare(&g, 44, 99, true);
    }
}

#[test]
fn test_lr1_many_lookaheads_agree_with_reference() {
    let mut g = base();
    for id in 100..240 {
        let mut token = g.tokens[&SymbolId(1)].clone();
        token.name = format!("t{id}");
        g.tokens.insert(SymbolId(id), token);
        // Each token follows the same nonterminal, in one or both contexts.
        add(&mut g, 12, vec![nt(11), term(id)]);
        if id % 3 == 0 {
            add(&mut g, 13, vec![nt(11), term(id)]);
        }
    }
    add(&mut g, 10, vec![term(1), nt(12)]);
    add(&mut g, 10, vec![term(2), nt(13)]);
    add(&mut g, 11, vec![term(3)]);
    add(&mut g, 11, vec![]);
    compare(&g, 10, 0, false);
}

#[test]
fn test_lr1_explicit_epsilon_reduces_without_a_transition() {
    let mut g = base();
    add(&mut g, 10, vec![nt(11), term(1)]);
    add(&mut g, 11, vec![Epsilon]);
    add(&mut g, 11, vec![term(2)]);
    compare(&g, 10, 0, false);
    add(&mut g, 44, vec![nt(10)]);
    compare(&g, 44, 99, true);
}

#[test]
fn test_automaton_propagates_unnormalized_closure_error() {
    let mut g = base();
    add(&mut g, 10, vec![nt(11), Optional(Box::new(term(1)))]);
    add(&mut g, 11, vec![term(2)]);
    // compute() normalizes a clone. The raw rules passed to the automaton
    // must not turn an invalid FIRST computation into a partial table.
    let ff = FirstFollowSets::compute(&g).unwrap();
    let result = build_lr1_automaton(&g, &ff);
    assert!(matches!(
        result,
        Err(GLRError::ComplexSymbolsNotNormalized { .. })
    ));
}

#[test]
fn test_automaton_checks_rule_capacity_including_the_augmented_start() {
    let mut g = base();
    add(&mut g, 10, vec![]);
    let ff = FirstFollowSets::compute(&g).unwrap();
    let rules = g.rules.get_mut(&SymbolId(10)).unwrap();
    // Repeated empty alternatives have the same FIRST/FOLLOW sets.
    rules.resize(usize::from(u16::MAX) + 1, rules[0].clone());
    let result = build_lr1_automaton(&g, &ff);
    assert!(
        matches!(result, Err(GLRError::StateMachine(reason)) if reason.contains("Rule ID overflow"))
    );
}

#[test]
fn test_last_representable_goto_and_missing_edge_sentinel() {
    // S → aⁿ B, B → a creates n + 4 states. B is the final GOTO.
    // u16::MAX means "no edge" in ParseTable::goto, even on a valid row.
    let build = |n| {
        let mut g = base();
        let mut rhs = vec![term(1); n];
        rhs.push(nt(11));
        add(&mut g, 10, rhs);
        add(&mut g, 11, vec![term(1)]);
        let ff = FirstFollowSets::compute(&g).unwrap();
        build_lr1_automaton(&g, &ff)
    };
    let max_states = usize::from(u16::MAX);
    let table = build(max_states - 4).unwrap();
    assert_eq!(table.state_count, max_states);
    assert_eq!(
        table.goto(StateId(u16::MAX - 3), SymbolId(11)),
        Some(StateId(u16::MAX - 1))
    );
    drop(table);
    assert!(matches!(
        build(max_states - 3),
        Err(GLRError::StateMachine(reason)) if reason.contains("State ID")
    ));
}

#[test]
fn test_automaton_rejects_wide_rules_before_materializing_their_states() {
    let mut g = base();
    add(&mut g, 10, vec![term(1)]);
    let ff = FirstFollowSets::compute(&g).unwrap();
    // Only the length changes. FIRST and FOLLOW are unchanged.
    let rule = g.rules.get_mut(&SymbolId(10)).unwrap().first_mut().unwrap();
    rule.rhs.resize(usize::from(u16::MAX) + 1, term(1));
    for build in [build_lr1_automaton, build_lr1_automaton_v2] {
        let result = build(&g, &ff);
        assert!(
            matches!(result, Err(GLRError::StateMachine(reason)) if reason.contains("RHS length"))
        );
    }
}

#[test]
fn test_closure_index_does_not_outlive_the_grammar_revision() {
    let mut g = base();
    add(&mut g, 10, vec![nt(11)]);
    add(&mut g, 11, vec![term(1)]);
    let first = FirstFollowSets::compute(&g).unwrap();
    let before = ItemSetCollection::build_canonical_collection(&g, &first);
    assert!(!before.goto_table.contains_key(&(StateId(0), SymbolId(2))));
    add(&mut g, 11, vec![term(2)]);
    let second = FirstFollowSets::compute(&g).unwrap();
    let after = ItemSetCollection::build_canonical_collection(&g, &second);
    let target = after.goto_table[&(StateId(0), SymbolId(2))];
    let advanced = after.sets[0].goto(&term(2), &g, &second);
    assert_eq!(advanced.items, after.sets[usize::from(target.0)].items);
    assert_eq!(
        advanced.items,
        Items::from([LRItem::new(RuleId(2), 1, SymbolId(0))])
    );
    assert!(after.sets[0].goto(&nt(2), &g, &second).items.is_empty());
}

#[test]
fn test_explicit_epsilon_pops_no_input_in_the_real_driver() {
    for empty in [vec![Epsilon], vec![]] {
        let mut g = base();
        add(&mut g, 10, vec![term(3), nt(11), term(1)]);
        add(&mut g, 11, empty);
        add(&mut g, 11, vec![term(2)]);
        let ff = FirstFollowSets::compute(&g).unwrap();
        let table = build_lr1_automaton(&g, &ff).unwrap();
        let forest = adze_glr_core::Driver::new(&table)
            .parse_tokens([(3, 0, 1), (1, 1, 2)])
            .expect("the empty alternative must not consume the first token");
        assert_eq!(table.rule(RuleId(1)), (SymbolId(11), 0));
        assert_eq!(table.rule(RuleId(2)), (SymbolId(11), 1));
        let view = forest.view();
        let [root] = view.roots() else {
            panic!("expected one root")
        };
        assert_eq!(view.kind(*root), 10);
        let [first, empty_node, last] = view.best_children(*root) else {
            panic!("expected both tokens and an empty child");
        };
        assert_eq!(view.kind(*first), 3);
        assert_eq!(view.kind(*empty_node), 11);
        assert!(view.best_children(*empty_node).is_empty());
        assert_eq!(view.kind(*last), 1);

        let nonempty = adze_glr_core::Driver::new(&table)
            .parse_tokens([(3, 0, 1), (2, 1, 2), (1, 2, 3)])
            .expect("the other alternative consumes exactly one token");
        let view = nonempty.view();
        let [root] = view.roots() else {
            panic!("expected one root")
        };
        let [_, middle, _] = view.best_children(*root) else {
            panic!("expected the nonempty alternative between two tokens")
        };
        let [child] = view.best_children(*middle) else {
            panic!("expected one terminal child")
        };
        assert_eq!(view.kind(*child), 2);
    }
}

#[test]
fn test_nullable_reductions_are_local_to_the_item_lookahead() {
    // S -> p A x | q A y | r A. FOLLOW(A) is {x,y,EOF}, but each state
    // has exactly one valid reduction, even for the explicit epsilon form.
    for empty in [vec![], vec![Epsilon]] {
        let mut g = base();
        add(&mut g, 10, vec![term(1), nt(11), term(3)]);
        add(&mut g, 10, vec![term(2), nt(11), term(4)]);
        add(&mut g, 10, vec![term(5), nt(11)]);
        add(&mut g, 11, empty);
        let ff = FirstFollowSets::compute(&g).unwrap();
        let table = build_lr1_automaton(&g, &ff).unwrap();
        let lookaheads = [SymbolId(3), SymbolId(4), table.eof_symbol];
        for (prefix, expected) in [1, 2, 5].into_iter().zip(lookaheads) {
            let [Action::Shift(state)] = table.actions(table.initial_state, SymbolId(prefix))
            else {
                panic!("expected shift on {prefix}")
            };
            for lookahead in lookaheads {
                let actions = table.actions(*state, lookahead);
                if lookahead == expected {
                    assert_eq!(actions, [Action::Reduce(RuleId(3))]);
                } else {
                    assert!(
                        actions.is_empty(),
                        "unexpected reduction in {state:?} on {lookahead:?}: {actions:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn test_reject_mixed_epsilon_before_building_partial_states() {
    for rhs in [
        vec![term(1), Epsilon],
        vec![Epsilon, term(1)],
        vec![Epsilon, Epsilon],
    ] {
        let mut g = base();
        add(&mut g, 10, rhs);
        let ff = FirstFollowSets::compute(&g).unwrap();
        for build in [build_lr1_automaton, build_lr1_automaton_v2] {
            assert!(matches!(
                build(&g, &ff),
                Err(GLRError::ComplexSymbolsNotNormalized { .. })
            ));
        }
        assert!(
            ItemSetCollection::build_canonical_collection(&g, &ff)
                .sets
                .is_empty()
        );
    }
}

#[test]
fn test_v2_propagates_collection_failure() {
    let mut g = base();
    add(&mut g, 10, vec![nt(11), Optional(Box::new(term(1)))]);
    add(&mut g, 11, vec![term(2)]);
    let ff = FirstFollowSets::compute(&g).unwrap();
    assert!(matches!(
        build_lr1_automaton_v2(&g, &ff),
        Err(GLRError::ComplexSymbolsNotNormalized { .. })
    ));
}

#[test]
fn test_v2_keeps_zero_width_for_both_empty_encodings() {
    for empty in [vec![Epsilon], vec![]] {
        let mut g = base();
        add(&mut g, 10, empty);
        let ff = FirstFollowSets::compute(&g).unwrap();
        let table = build_lr1_automaton_v2(&g, &ff).unwrap();
        assert_eq!(table.rule(RuleId(0)), (SymbolId(10), 0));
    }
}

// A finite nonrecursive grammar. Every B0 word starts with z. No B0
// derivation can start with y. On p y the unique action after p is shift.
#[test]
fn test_only_reachable_sibling_shifts_without_forking_empty_branches() {
    use adze_glr_core::Driver;
    use adze_ir::builder::GrammarBuilder;
    let mut gb = GrammarBuilder::new("finite")
        .token("p", "p")
        .token("q", "q")
        .token("r", "r")
        .token("x", "x")
        .token("t", "t")
        .token("y", "y")
        .token("z", "z")
        .rule("S", vec!["p", "B0"])
        .rule("S", vec!["p", "y"])
        .rule("S", vec!["q", "A", "y"])
        .rule("S", vec!["r", "C", "y"])
        .rule("A", vec![])
        .rule("C", vec![]);
    for i in 0..11 {
        let b = format!("B{i}");
        let next = format!("B{}", i + 1);
        gb = gb
            .rule(&b, vec!["A", &next, "x"])
            .rule(&b, vec!["C", &next, "t"]);
    }
    let mut g = gb.rule("B11", vec!["z"]).start("S").build();
    let ff = FirstFollowSets::compute_normalized(&mut g).unwrap();
    let table = build_lr1_automaton(&g, &ff).unwrap();
    let p = g.find_symbol_by_name("p").unwrap();
    let y = g.find_symbol_by_name("y").unwrap();
    let forest = Driver::new(&table)
        .parse_tokens([(p.0.into(), 0, 1), (y.0.into(), 1, 2)])
        .expect("S -> p y is unique");
    let view = forest.view();
    let [root] = view.roots() else { panic!() };
    let [first, last] = view.best_children(*root) else {
        panic!()
    };
    assert_eq!(
        (view.kind(*first), view.kind(*last)),
        (p.0.into(), y.0.into())
    );
}
