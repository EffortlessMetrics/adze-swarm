use adze_ir::{FieldId, Grammar, ProductionId, Rule, Symbol, SymbolId};
use adze_tablegen::field_projection::unadmitted_nested_repeat_owners;
fn add(g: &mut Grammar, lhs: u16, rhs: Vec<Symbol>, fields: Vec<(FieldId, usize)>, p: u16) {
    g.add_rule(Rule {
        lhs: SymbolId(lhs),
        rhs,
        fields,
        precedence: None,
        associativity: None,
        production_id: ProductionId(p),
    });
}
fn base(item: Symbol) -> Grammar {
    let mut g = Grammar::new("p".into());
    g.fields.insert(FieldId(1), "xs".into());
    add(
        &mut g,
        10,
        vec![Symbol::Repeat(Box::new(item))],
        vec![(FieldId(1), 0)],
        0,
    );
    g
}
#[test]
fn test_leaf_nonterminal_repeat_with_choice_shaped_target_is_not_denied() {
    // Repeat(NonTerminal(20)) is a leaf item per producer; 20 is a user rule with 2 single-symbol alts (Choice aux shape)
    let mut g = base(Symbol::NonTerminal(SymbolId(20)));
    g.rule_names.insert(SymbolId(20), "item".into());
    add(&mut g, 20, vec![Symbol::Terminal(SymbolId(1))], vec![], 1);
    add(&mut g, 20, vec![Symbol::Terminal(SymbolId(2))], vec![], 2);
    let sites = g.try_normalize_with_repeat_field_origins().unwrap();
    assert_eq!(sites.len(), 1);
    assert!(!sites[0].is_nested_composite());
    assert!(
        unadmitted_nested_repeat_owners(&g).is_empty(),
        "leaf NT repeat must not be denied"
    );
}
#[test]
fn test_multi_alternative_owner_nested_repeat_is_denied() {
    let mut g = base(Symbol::Choice(vec![
        Symbol::Terminal(SymbolId(1)),
        Symbol::Terminal(SymbolId(2)),
    ]));
    add(&mut g, 10, vec![Symbol::Terminal(SymbolId(1))], vec![], 9);
    let sites = g.try_normalize_with_repeat_field_origins().unwrap();
    assert_eq!(sites.len(), 1);
    assert_eq!(
        unadmitted_nested_repeat_owners(&g),
        vec![SymbolId(10)],
        "multi-alt nested owner must be denied"
    );
}
#[test]
fn test_remap_drops_origin_with_unmapped_item() {
    use adze_ir::remap_repeat_field_origins;
    use std::collections::HashMap;
    let mut g = base(Symbol::NonTerminal(SymbolId(11)));
    add(&mut g, 11, vec![Symbol::Terminal(SymbolId(1))], vec![], 1);
    add(
        &mut g,
        11,
        vec![Symbol::Terminal(SymbolId(1)), Symbol::Terminal(SymbolId(1))],
        vec![],
        2,
    );
    let mut origins = g.try_normalize_with_repeat_field_origins().unwrap();
    let map: HashMap<SymbolId, SymbolId> = [
        (SymbolId(10), SymbolId(7)),
        (origins[0].helper(), SymbolId(4)),
    ]
    .into_iter()
    .collect();
    remap_repeat_field_origins(&mut origins, &map);
    assert!(
        origins.is_empty(),
        "item unmapped -> must drop, not retain stale item"
    );
}
