//! Repeat-field origins must survive optimizer left-recursion elimination.
//!
//! Normalization emits `helper -> helper item | epsilon`; the optimizer
//! rewrites that left-recursive helper to entry `helper -> epsilon loop`,
//! `loop -> item loop | epsilon`. The origin must be retargeted to the new
//! loop helper instead of being dropped or left pointing at stale rules.
use adze_ir::{FieldId, Grammar, GrammarOptimizer, ProductionId, Rule, Symbol, SymbolId};

fn term(n: u16) -> Symbol {
    Symbol::Terminal(SymbolId(n))
}
fn named(n: u16) -> Symbol {
    Symbol::NonTerminal(SymbolId(n))
}
fn add(g: &mut Grammar, lhs: u16, rhs: Vec<Symbol>, fields: Vec<(FieldId, usize)>, p: u16) {
    g.add_rule(Rule {
        lhs: SymbolId(lhs),
        rhs,
        fields,
        production_id: ProductionId(p),
        associativity: None,
        precedence: None,
    });
}
fn fixture() -> Grammar {
    let mut g = Grammar::new("bracketed-items".into());
    g.fields.insert(FieldId(1), "items".into());
    g.rule_names.insert(SymbolId(11), "item".into());
    g.rule_names.insert(SymbolId(10), "source_file".into());
    g.start_symbol = Some(SymbolId(10));
    for (id, name) in [(1, "num"), (2, "lb"), (3, "rb")] {
        g.tokens.insert(
            SymbolId(id),
            adze_ir::Token {
                name: name.into(),
                pattern: adze_ir::TokenPattern::String(name.into()),
                fragile: false,
            },
        );
    }
    add(
        &mut g,
        10,
        vec![term(2), Symbol::Repeat(Box::new(named(11))), term(3)],
        vec![(FieldId(1), 1)],
        0,
    );
    // Two alternatives: the item is not inlined away by the optimizer.
    add(&mut g, 11, vec![term(1)], vec![], 1);
    add(&mut g, 11, vec![term(1), term(1)], vec![], 2);
    g
}

#[test]
fn test_repeat_origin_survives_left_recursion_elimination_and_renumbering() {
    let mut g = fixture();
    let mut origins = g.try_normalize_with_repeat_field_origins().unwrap();
    assert_eq!(origins.len(), 1);
    let mut legacy = g.clone();
    let mut plain = GrammarOptimizer::new();
    plain.optimize(&mut legacy);

    let mut optimizer = GrammarOptimizer::new();
    let stats = optimizer.optimize_with_repeat_field_origins(&mut g, &mut origins);
    assert!(stats.optimized_left_recursion >= 1, "{stats:?}");
    assert_eq!(
        g, legacy,
        "origin-aware optimize must not change the grammar"
    );

    let [site] = origins.as_slice() else {
        panic!("origin must be preserved through left-recursion elimination, got {origins:?}")
    };
    // Caller-held and stored origins receive the same retargeting.
    assert_eq!(g.repeat_field_origins, origins);
    // The site still points at the entry helper; the loop moved to a new helper.
    assert_ne!(site.entry_helper(), site.helper());
    let owner_rules = &g.rules[&site.source_rule().owner];
    let owner_rule = &owner_rules[site.source_rule().alternative];
    assert_eq!(
        owner_rule.rhs.get(site.lowered_rhs_position()),
        Some(&named(site.entry_helper().0))
    );
    // Entry leads to the loop helper.
    assert!(
        g.rules[&site.entry_helper()]
            .iter()
            .any(|r| r.rhs.contains(&named(site.helper().0))),
        "entry helper must reach the loop helper"
    );
    // Transformed loop: `loop -> item loop | <empty>`.
    let loop_rules = &g.rules[&site.helper()];
    assert_eq!(
        loop_rules[site.recursive_alternative()].rhs,
        [site.item().clone(), named(site.helper().0)]
    );
    let empty = &loop_rules[site.empty_alternative()].rhs;
    assert!(empty.is_empty() || empty == &[Symbol::Epsilon], "{empty:?}");
    assert_ne!(site.recursive_alternative(), site.empty_alternative());
    assert_eq!(site.field(), FieldId(1));
}

#[test]
fn test_repeat_origin_entry_equals_helper_before_optimizer() {
    let mut g = fixture();
    let origins = g.try_normalize_with_repeat_field_origins().unwrap();
    let [site] = origins.as_slice() else {
        panic!("one origin")
    };
    assert_eq!(site.entry_helper(), site.helper());
    let rules = &g.rules[&site.helper()];
    assert_eq!(
        rules[site.recursive_alternative()].rhs,
        [named(site.helper().0), site.item().clone()]
    );
}
