//! Subtype facts must be the transitive closure over nested supertypes.

use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};
use adze_tablegen::field_schema::subtype_semantics_for_grammar;

fn nested_grammar() -> Grammar {
    let mut g = Grammar::new("nested".into());
    g.tokens.insert(
        SymbolId(1),
        Token {
            name: "num".into(),
            pattern: TokenPattern::Regex(r"\d+".into()),
            fragile: false,
        },
    );
    for (id, name) in [(10u16, "expr"), (11, "term"), (12, "leaf"), (13, "binary")] {
        g.rule_names.insert(SymbolId(id), name.into());
    }
    let mut pid = 0u16;
    let mut add = |g: &mut Grammar, lhs: u16, rhs: Vec<Symbol>| {
        g.add_rule(Rule {
            lhs: SymbolId(lhs),
            rhs,
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(pid),
        });
        pid += 1;
    };
    add(&mut g, 10, vec![Symbol::NonTerminal(SymbolId(11))]);
    add(&mut g, 10, vec![Symbol::NonTerminal(SymbolId(13))]);
    add(&mut g, 11, vec![Symbol::NonTerminal(SymbolId(12))]);
    add(&mut g, 12, vec![Symbol::Terminal(SymbolId(1))]);
    add(
        &mut g,
        13,
        vec![
            Symbol::NonTerminal(SymbolId(10)),
            Symbol::Terminal(SymbolId(1)),
            Symbol::NonTerminal(SymbolId(10)),
        ],
    );
    g.supertypes.push(SymbolId(10));
    g.supertypes.push(SymbolId(11));
    g
}

#[test]
fn subtype_semantics_include_transitive_leaf_through_nested_supertype() {
    let subs = subtype_semantics_for_grammar(&nested_grammar());
    let expr = subs
        .get(&SymbolId(10))
        .expect("expr supertype facts must be present");
    // Direct: term (11), binary (13). Transitive through term: leaf (12).
    // The intermediate supertype is kept; the ancestor never lists itself
    // (binary reaches expr again, which must not re-enter its own list).
    assert_eq!(
        expr,
        &vec![
            Symbol::NonTerminal(SymbolId(11)),
            Symbol::NonTerminal(SymbolId(12)),
            Symbol::NonTerminal(SymbolId(13)),
        ],
        "expr subtypes must close transitively over term: {expr:?}"
    );
    assert_eq!(
        subs.get(&SymbolId(11)).expect("term facts"),
        &vec![Symbol::NonTerminal(SymbolId(12))],
        "term subtypes stay direct"
    );
}

#[test]
fn subtype_semantics_are_cycle_safe() {
    let mut g = nested_grammar();
    // Add a cycle: leaf -> expr (expr -> term -> leaf -> expr ...).
    g.add_rule(Rule {
        lhs: SymbolId(12),
        rhs: vec![Symbol::NonTerminal(SymbolId(10))],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(90),
    });
    g.supertypes.push(SymbolId(12));
    let subs = subtype_semantics_for_grammar(&g);
    for (supertype, targets) in &subs {
        assert!(
            !targets.contains(&Symbol::NonTerminal(*supertype)),
            "supertype {supertype:?} must never list itself: {targets:?}"
        );
    }
}
