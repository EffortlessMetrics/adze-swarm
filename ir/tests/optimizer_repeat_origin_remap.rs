//! Repeat/optional origins must not go stale when the optimizer renumbers.
use adze_ir::{
    FieldId, Grammar, GrammarOptimizer, ProductionId, Rule, SourceRuleId, Symbol, SymbolId, Token,
    TokenPattern, remap_repeat_field_origins,
};
use std::collections::HashMap;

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
            Token {
                name: name.into(),
                pattern: TokenPattern::String(name.into()),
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
fn test_remap_repeat_field_origins_mirrors_compiler_identity() {
    let mut g = fixture();
    let mut origins = g.try_normalize_with_repeat_field_origins().unwrap();
    assert_eq!(origins.len(), 1);
    assert_eq!(origins[0].helper(), SymbolId(1011));

    let map: HashMap<SymbolId, SymbolId> = [
        (SymbolId(10), SymbolId(7)),
        (SymbolId(1011), SymbolId(4)),
        (SymbolId(11), SymbolId(6)),
    ]
    .into_iter()
    .collect();
    remap_repeat_field_origins(&mut origins, &map);
    let [site] = origins.as_slice() else {
        panic!("mapped origin retained")
    };
    assert_eq!(
        site.source_rule(),
        SourceRuleId {
            owner: SymbolId(7),
            alternative: 0
        }
    );
    assert_eq!(site.helper(), SymbolId(4));
    assert_eq!(site.entry_helper(), SymbolId(4));
    assert_eq!(site.item(), &named(6));
    assert_eq!(
        (site.source_rhs_position(), site.lowered_rhs_position()),
        (1, 1)
    );

    // An origin whose helper has no successor is dropped, not left stale.
    let origins = g.try_normalize_with_repeat_field_origins().unwrap();
    assert!(origins.is_empty(), "already-normalized grammar");
    let mut g2 = fixture();
    let mut origins = g2.try_normalize_with_repeat_field_origins().unwrap();
    let incomplete: HashMap<SymbolId, SymbolId> =
        [(SymbolId(10), SymbolId(7))].into_iter().collect();
    remap_repeat_field_origins(&mut origins, &incomplete);
    assert!(origins.is_empty());
}

#[test]
fn test_optimize_with_repeat_field_origins_never_leaves_stale_origin() {
    let mut g = fixture();
    let mut origins = g.try_normalize_with_repeat_field_origins().unwrap();
    let stale = origins[0].clone();
    assert_eq!(g.repeat_field_origins, origins);
    GrammarOptimizer::new().optimize_with_repeat_field_origins(&mut g, &mut origins);
    // This fixture's repeat helper is rewritten by left-recursion
    // elimination: the origin is preserved, retargeted to the new loop
    // helper, instead of being dropped or left stale.
    assert_eq!(
        origins.len(),
        1,
        "left-recursion-rewritten helper origin must be preserved, got {origins:?}"
    );
    assert_eq!(g.repeat_field_origins, origins);
    // No retained origin may still carry the pre-optimization IDs.
    for site in &origins {
        assert_ne!(site.helper(), stale.helper());
        assert_ne!(site.entry_helper(), stale.helper());
        assert_ne!(site.source_rule().owner, stale.source_rule().owner);
        assert_ne!(site.item(), stale.item());
        // And every retained origin must describe an actual site: the
        // owner's RHS points at the entry helper, which reaches the loop.
        let rule = &g.rules[&site.source_rule().owner][site.source_rule().alternative];
        assert_eq!(
            rule.rhs[site.lowered_rhs_position()],
            Symbol::NonTerminal(site.entry_helper())
        );
        assert!(
            g.rules[&site.entry_helper()]
                .iter()
                .any(|r| r.rhs.contains(&Symbol::NonTerminal(site.helper()))),
            "entry helper must reach the loop helper"
        );
        let helper_rules = &g.rules[&site.helper()];
        assert_eq!(
            helper_rules[site.recursive_alternative()].rhs,
            [site.item().clone(), Symbol::NonTerminal(site.helper())]
        );
    }
    // The stored optional provenance path (remap_compiler_identity) is the
    // mirror: this grammar has none, so nothing may be invented.
    assert!(g.optional_origins.is_empty());
}

#[test]
fn normalized_optional_keeps_its_present_nonterminal_and_absent_branch() {
    let mut g = fixture();
    g.rules[&SymbolId(10)][0].rhs[1] = Symbol::Optional(Box::new(named(11)));
    g.try_normalize().unwrap();
    adze_ir::field_origin::validate(&g).unwrap();
    assert_eq!(g.optional_field_origins.len(), 1);
    GrammarOptimizer::new().optimize(&mut g);
    g.validate().unwrap();
    adze_ir::field_origin::validate(&g).unwrap();
    assert_eq!(g.optional_field_origins.len(), 1);
    let site = &g.optional_field_origins[0];
    let helper = &g.optional_origins[&site.helper];
    let Symbol::NonTerminal(item) = helper.present else {
        panic!("the optional still wraps the named item");
    };
    assert_eq!(g.rule_names[&item], "item");
    assert_eq!(g.rules[&item].len(), 2);
}

#[test]
fn test_optimize_keeps_stored_optional_origins_consistent() {
    let mut g = Grammar::new("opt".into());
    g.fields.insert(FieldId(1), "value".into());
    g.start_symbol = Some(SymbolId(10));
    g.rule_names.insert(SymbolId(10), "source_file".into());
    for (id, name, pattern) in [
        (1, "num", TokenPattern::Regex(r"\d+".into())),
        (4, "num2", TokenPattern::Regex(r"\d+".into())),
        (3, "gt", TokenPattern::String(">".into())),
    ] {
        g.tokens.insert(
            SymbolId(id),
            Token {
                name: name.into(),
                pattern,
                fragile: false,
            },
        );
    }
    add(
        &mut g,
        10,
        vec![term(1), Symbol::Optional(Box::new(term(4))), term(3)],
        vec![(FieldId(1), 1)],
        0,
    );
    g.normalize();
    GrammarOptimizer::new().optimize(&mut g);
    assert_eq!(g.optional_field_origins.len(), 1);
    let origin = &g.optional_field_origins[0];
    assert_eq!(Some(origin.source_rule.owner), g.start_symbol);
    assert_eq!(
        g.rules[&origin.source_rule.owner][origin.source_rule.alternative].rhs
            [origin.lowered_rhs_position],
        Symbol::NonTerminal(origin.helper)
    );
    assert!(g.optional_origins.contains_key(&origin.helper));
}
