//! #979/#978/#980: normalization must leave source identity intact.
//!
//! Source rules keep their bucket order and dense `RuleId`s, so a grammar
//! that relies on the legacy first-rule start keeps its start; helper IDs
//! never reuse an identity that retained provenance already names; and a
//! construct with no normalized form is refused instead of leaving a
//! helper reference that nothing defines.

use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{
    FieldId, Grammar, GrammarError, OptionalFieldOrigin, OptionalOrigin, ProductionId, Rule,
    RuleId, SourceRuleId, Symbol, SymbolId, Token, TokenPattern,
};

fn token(name: &str) -> Token {
    Token {
        name: name.to_string(),
        pattern: TokenPattern::String(name.to_string()),
        fragile: false,
    }
}

fn rule(lhs: u16, rhs: Vec<Symbol>, production: u16) -> Rule {
    Rule {
        lhs: SymbolId(lhs),
        rhs,
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(production),
    }
}

fn terminal(id: u16) -> Symbol {
    Symbol::Terminal(SymbolId(id))
}

fn optional(symbol: Symbol) -> Symbol {
    Symbol::Optional(Box::new(symbol))
}

/// `s -> a? b` with no declared start: the legacy default start is the
/// first rule, which must still be `s` after helpers are allocated.
fn implicit_start_grammar() -> Grammar {
    let mut grammar = Grammar::new("implicit_start".to_string());
    grammar.tokens.insert(SymbolId(2), token("a"));
    grammar.tokens.insert(SymbolId(3), token("b"));
    grammar.rule_names.insert(SymbolId(1), "s".to_string());
    grammar.add_rule(rule(1, vec![optional(terminal(2)), terminal(3)], 0));
    grammar
}

#[test]
fn test_normalize_implicit_start_first_rule_stays_first() {
    let mut grammar = implicit_start_grammar();
    assert_eq!(grammar.explicit_start_symbol(), None);

    grammar.try_normalize().expect("normalizes");

    assert_eq!(
        grammar.rules.keys().next().copied(),
        Some(SymbolId(1)),
        "a helper displaced the first source rule"
    );
}

#[test]
fn test_normalize_implicit_start_table_keeps_source_start() {
    // Downstream witness: the table builder seeds its start from the first
    // rule when no start is declared. A helper in that slot would make the
    // parser accept `a?` instead of `a? b`.
    let mut grammar = implicit_start_grammar();
    let first_follow = FirstFollowSets::compute_normalized(&mut grammar).expect("first/follow");
    let table = build_lr1_automaton(&grammar, &first_follow).expect("automaton");

    assert_eq!(table.start_symbol(), SymbolId(1));
}

#[test]
fn test_normalize_source_rules_keep_order_and_rule_ids() {
    // Three source buckets; the first and last need helpers, the last one
    // through two passes (a choice nested in a repeat).
    let mut grammar = Grammar::new("order".to_string());
    grammar.tokens.insert(SymbolId(10), token("a"));
    grammar.tokens.insert(SymbolId(11), token("b"));
    grammar.add_rule(rule(1, vec![optional(terminal(10)), terminal(11)], 0));
    grammar.add_rule(rule(1, vec![terminal(11)], 1));
    grammar.add_rule(rule(2, vec![terminal(10)], 2));
    grammar.add_rule(rule(
        3,
        vec![Symbol::Repeat(Box::new(Symbol::Choice(vec![
            terminal(10),
            terminal(11),
        ])))],
        3,
    ));
    let source: Vec<(RuleId, SymbolId, ProductionId)> = grammar
        .all_rules_with_ids()
        .map(|(id, rule)| (id, rule.lhs, rule.production_id))
        .collect();

    grammar.try_normalize().expect("normalizes");

    let normalized: Vec<(RuleId, SymbolId, ProductionId)> = grammar
        .all_rules_with_ids()
        .map(|(id, rule)| (id, rule.lhs, rule.production_id))
        .collect();
    assert_eq!(
        &normalized[..source.len()],
        &source[..],
        "source rules must keep their RuleId, owner and production slot"
    );
    let keys: Vec<SymbolId> = grammar.rules.keys().copied().collect();
    assert_eq!(&keys[..3], &[SymbolId(1), SymbolId(2), SymbolId(3)]);
    assert!(keys.len() > 3, "helpers follow the source buckets");
    for (rule_id, rule) in grammar.all_rules_with_ids() {
        assert_eq!(
            grammar.production_id_for_rule(rule_id),
            Some(rule.production_id)
        );
    }

    let once = grammar.clone();
    grammar.try_normalize().expect("second normalization");
    assert_eq!(grammar, once, "second normalization is the identity");
}

#[test]
fn test_normalize_empty_choice_is_typed_error_and_atomic() {
    // An empty choice has no alternative, so its helper would have no
    // rule: the owner would reference a symbol that nothing defines.
    for rhs in [
        vec![terminal(2), Symbol::Choice(vec![])],
        vec![optional(Symbol::Sequence(vec![
            terminal(2),
            Symbol::Choice(vec![]),
        ]))],
    ] {
        let mut grammar = Grammar::new("empty_choice".to_string());
        grammar.tokens.insert(SymbolId(2), token("a"));
        grammar.add_rule(rule(1, rhs, 0));
        let before = grammar.clone();

        let error = grammar
            .try_normalize()
            .expect_err("empty choice is refused");

        assert!(
            matches!(error, GrammarError::EmptyChoice { lhs } if lhs == SymbolId(1)),
            "expected EmptyChoice for rule 1, got {error:?}"
        );
        assert_eq!(grammar, before, "refusal must not mutate the grammar");
    }
}

#[test]
fn test_normalize_helper_avoids_retained_provenance_ids() {
    // Retained optional provenance names carriers by SymbolId. A fresh
    // helper on such an ID would overwrite or impersonate that record.
    // Without the reservation the first helper candidates are 1004, 1005
    // and 1006 (maximum occupied ID 4, plus the historical band).
    let mut grammar = Grammar::new("provenance".to_string());
    grammar.tokens.insert(SymbolId(2), token("a"));
    grammar.fields.insert(FieldId(0), "f".to_string());
    grammar.add_rule(rule(
        1,
        vec![
            optional(terminal(2)),
            optional(terminal(2)),
            optional(terminal(2)),
        ],
        0,
    ));
    grammar.add_rule(rule(4, vec![terminal(2)], 1));
    let retained = OptionalOrigin {
        present: Symbol::NonTerminal(SymbolId(1005)),
        present_alternative: 5,
        empty_alternative: 6,
    };
    grammar
        .optional_origins
        .insert(SymbolId(1004), retained.clone());
    grammar.optional_field_origins.push(OptionalFieldOrigin {
        source_rule: SourceRuleId {
            owner: SymbolId(4),
            alternative: 0,
        },
        source_rhs_position: 0,
        lowered_rhs_position: 0,
        field: FieldId(0),
        helper: SymbolId(1006),
    });

    grammar.try_normalize().expect("normalizes");

    assert_eq!(
        grammar.optional_origins.get(&SymbolId(1004)),
        Some(&retained),
        "a fresh helper overwrote retained optional provenance"
    );
    for reserved in [1004, 1005, 1006] {
        assert!(
            !grammar.rules.contains_key(&SymbolId(reserved)),
            "helper reused provenance identity {reserved}"
        );
    }
}
