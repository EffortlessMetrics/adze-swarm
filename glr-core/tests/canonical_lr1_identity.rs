//! The canonical collection is keyed by syntax rules, dot positions AND
//! lookaheads. Shared production metadata must never identify a state (#1060).
use adze_glr_core::{
    Action, FirstFollowSets, GLRError, ItemSetCollection, LRItem, build_lr1_automaton,
};
use adze_ir::{
    ExternalToken, Grammar, GrammarError, ProductionId, Rule, RuleId, StateId,
    Symbol::{self, Epsilon, External, NonTerminal as N, Terminal as T},
    SymbolId,
};
use std::collections::BTreeSet;

fn rule(lhs: SymbolId, rhs: Vec<Symbol>) -> Rule {
    Rule {
        lhs,
        rhs,
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(0),
    }
}

fn items(entries: &[(u16, usize, u16)]) -> BTreeSet<LRItem> {
    entries
        .iter()
        .map(|&(r, dot, look)| LRItem::new(RuleId(r), dot, SymbolId(look)))
        .collect()
}

#[test]
fn test_explicit_epsilon_has_a_reduction_but_no_transition() {
    // S -> A B, A -> ε | x, B -> ε | external. Thus A's lookaheads are
    // both the caller's EOF and the external, even through the nullable B.
    let [s, a, b, x, ext] = [90, 12, 30, 5, 401].map(SymbolId);
    let mut g = Grammar::new("nullable".into());
    g.set_start_symbol(s);
    g.externals.push(ExternalToken {
        name: "ext".into(),
        symbol_id: ext,
    });
    g.add_rule(rule(s, vec![N(a), N(b)]));
    g.add_rule(rule(a, vec![Epsilon]));
    g.add_rule(rule(a, vec![T(x)]));
    g.add_rule(rule(b, vec![Epsilon]));
    g.add_rule(rule(b, vec![External(ext)]));
    let ff = FirstFollowSets::compute(&g).unwrap();
    let c = ItemSetCollection::build_canonical_collection(&g, &ff);
    assert_eq!(
        c.sets[0].items,
        items(&[(0, 0, 0), (1, 0, 0), (1, 0, 401), (2, 0, 0), (2, 0, 401)])
    );
    assert_eq!(c.sets.len(), 5);
    let after_a = c.goto_table[&(StateId(0), a)];
    assert_eq!(
        c.sets[usize::from(after_a.0)].items,
        items(&[(0, 1, 0), (3, 0, 0), (4, 0, 0)])
    );
    assert_eq!(c.goto_table.len(), 4);
    assert!(c.symbol_is_terminal[&ext]);
    assert!(!c.symbol_is_terminal[&a]);
    assert!(!c.symbol_is_terminal.contains_key(&SymbolId(0)));
    let aug = ItemSetCollection::build_canonical_collection_augmented(&g, &ff, s, s, SymbolId(402));
    assert_eq!(
        aug.sets[0].items,
        items(&[
            (0, 0, 402),
            (1, 0, 402),
            (1, 0, 401),
            (2, 0, 402),
            (2, 0, 401)
        ])
    );
    assert_eq!(aug.goto_table, c.goto_table);
}

#[test]
fn test_equal_cores_in_distinct_contexts_remain_distinct() {
    // S -> p A x | q A y | r A x, A -> t | t. The two A productions
    // share their shape and metadata, but both reductions must survive.
    let [s, a, p, q, r, x, y, t] = [100, 200, 1, 2, 3, 4, 5, 6].map(SymbolId);
    let mut g = Grammar::new("contexts".into());
    g.set_start_symbol(s);
    for (prefix, suffix) in [(p, x), (q, y), (r, x)] {
        g.add_rule(rule(s, vec![T(prefix), N(a), T(suffix)]));
    }
    g.add_rule(rule(a, vec![T(t)]));
    g.add_rule(rule(a, vec![T(t)]));
    let ff = FirstFollowSets::compute(&g).unwrap();
    let c = ItemSetCollection::build_canonical_collection(&g, &ff);
    let shift = |prefix| c.goto_table[&(c.goto_table[&(StateId(0), prefix)], t)];
    assert_eq!(shift(p), shift(r));
    assert_ne!(shift(p), shift(q));
    assert_eq!(
        c.sets[usize::from(shift(p).0)].items,
        items(&[(3, 1, 4), (4, 1, 4)])
    );
    assert_eq!(
        c.sets[usize::from(shift(q).0)].items,
        items(&[(3, 1, 5), (4, 1, 5)])
    );
    assert_eq!(c.sets.len(), 12);
    let table = build_lr1_automaton(&g, &ff).unwrap();
    let step = |state, symbol| match table.actions(state, symbol) {
        [Action::Shift(target)] => *target,
        other => panic!("expected a shift on {symbol:?}, found {other:?}"),
    };
    let reductions = [Action::Reduce(RuleId(3)), Action::Reduce(RuleId(4))];
    for (prefix, allowed, excluded) in [(p, x, y), (q, y, x), (r, x, y)] {
        let state = step(step(table.initial_state, prefix), t);
        assert_eq!(table.actions(state, allowed), reductions);
        assert!(table.actions(state, excluded).is_empty());
    }
}

#[test]
fn test_augmentation_needs_a_representable_rule_id() {
    let s = SymbolId(1);
    let mut g = Grammar::new("full".into());
    g.set_start_symbol(s);
    let count = usize::from(u16::MAX) + 1;
    g.rules
        .insert(s, vec![rule(s, vec![T(SymbolId(2))]); count]);
    let ff = FirstFollowSets::compute(&g).unwrap();
    assert!(matches!(
        build_lr1_automaton(&g, &ff),
        Err(GLRError::GrammarError(GrammarError::RuleSpaceExhausted))
    ));
}

#[test]
fn test_unnormalized_suffix_cannot_return_a_partial_automaton() {
    let [s, a, x] = [SymbolId(1), SymbolId(2), SymbolId(3)];
    let mut g = Grammar::new("complex".into());
    g.set_start_symbol(s);
    g.add_rule(rule(s, vec![N(a), Symbol::Optional(Box::new(T(x)))]));
    g.add_rule(rule(a, vec![T(x)]));
    let ff = FirstFollowSets::compute(&g).unwrap();
    assert!(matches!(
        build_lr1_automaton(&g, &ff),
        Err(GLRError::ComplexSymbolsNotNormalized { .. })
    ));
}

#[test]
fn test_both_empty_representations_reduce_without_popping_a_child() {
    for rhs in [vec![], vec![Epsilon]] {
        let s = SymbolId(20);
        let mut g = Grammar::new("empty".into());
        g.set_start_symbol(s);
        g.add_rule(rule(s, rhs));
        let ff = FirstFollowSets::compute(&g).unwrap();
        let table = build_lr1_automaton(&g, &ff).unwrap();
        assert_eq!(table.rule(RuleId(0)), (s, 0));
        assert_eq!(
            table.actions(table.initial_state, table.eof_symbol),
            [Action::Reduce(RuleId(0))]
        );
    }
}
