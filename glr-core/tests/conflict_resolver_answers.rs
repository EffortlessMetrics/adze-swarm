//! `ConflictResolver` reports only distinct actions and honors precedence.

use adze_glr_core::{
    Action, Conflict, ConflictResolver, ConflictType, FirstFollowSets, ItemSetCollection,
};
use adze_ir::{
    Grammar, PrecedenceKind, ProductionId, Rule, RuleId, StateId, Symbol, SymbolId, Token,
    TokenPattern,
};

const A: SymbolId = SymbolId(1);
const B: SymbolId = SymbolId(2);
const S: SymbolId = SymbolId(10);

/// `S -> a b | a`, with the given static precedence on each rule.
fn grammar(levels: [Option<i16>; 2]) -> Grammar {
    let mut grammar = Grammar::new("answers".into());
    for (id, name) in [(A, "a"), (B, "b")] {
        grammar.tokens.insert(
            id,
            Token {
                name: name.into(),
                pattern: TokenPattern::String(name.into()),
                fragile: false,
            },
        );
    }
    grammar.rule_names.insert(S, "S".into());
    let bodies = [
        vec![Symbol::Terminal(A), Symbol::Terminal(B)],
        vec![Symbol::Terminal(A)],
    ];
    let rules = bodies
        .into_iter()
        .zip(levels)
        .enumerate()
        .map(|(id, (rhs, level))| Rule {
            lhs: S,
            rhs,
            precedence: level.map(PrecedenceKind::Static),
            associativity: None,
            fields: vec![],
            production_id: ProductionId(id as u16),
        })
        .collect();
    grammar.rules.insert(S, rules);
    grammar
}

#[test]
fn a_shift_shared_by_two_rules_is_not_a_conflict() {
    let grammar = grammar([None, None]);
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let collection = ItemSetCollection::build_canonical_collection(&grammar, &sets);

    let found = ConflictResolver::detect_conflicts(&collection, &grammar, &sets);

    assert!(found.conflicts.is_empty(), "{:?}", found.conflicts);
}

#[test]
fn reduce_reduce_prefers_precedence_then_rule_order() {
    for (levels, winner) in [
        ([Some(1), Some(5)], 1),
        ([Some(5), Some(1)], 0),
        ([Some(-1), None], 1),
        ([None, None], 0),
        ([Some(3), Some(3)], 0),
    ] {
        let mut resolver = ConflictResolver {
            conflicts: vec![Conflict {
                state: StateId(0),
                symbol: A,
                actions: vec![Action::Reduce(RuleId(1)), Action::Reduce(RuleId(0))],
                conflict_type: ConflictType::ReduceReduce,
            }],
        };
        resolver.resolve_conflicts(&grammar(levels));
        assert_eq!(
            resolver.conflicts[0].actions,
            [Action::Reduce(RuleId(winner))],
            "{levels:?}"
        );
    }
}
