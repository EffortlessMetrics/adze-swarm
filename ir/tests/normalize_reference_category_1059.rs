//! #1059: normalization admits a reference only through a category the
//! grammar defines for the referenced symbol.
//!
//! Table construction dispatches on the reference variant. A rule owner
//! named as a terminal becomes a token the lexer never produces; a token or
//! external token named as a nonterminal becomes a symbol that derives
//! nothing. Both used to build silently.

use adze_glr_core::FirstFollowSets;
use adze_ir::{
    ExternalToken, Grammar, GrammarError, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern,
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

/// Start `1`, token `2`, second rule owner `3 -> 2`, external token `4`.
fn base(start_rhs: Vec<Symbol>) -> Grammar {
    let mut grammar = Grammar::new("category".to_string());
    grammar.start_symbol = Some(SymbolId(1));
    grammar.tokens.insert(SymbolId(2), token("a"));
    grammar.externals.push(ExternalToken {
        name: "scanned".to_string(),
        symbol_id: SymbolId(4),
    });
    grammar.add_rule(rule(1, start_rhs, 0));
    grammar.add_rule(rule(3, vec![Symbol::Terminal(SymbolId(2))], 1));
    grammar
}

fn assert_refused(start_rhs: Vec<Symbol>, symbol: u16, referenced_as: &str, defined_as: &str) {
    let mut grammar = base(start_rhs);
    let before = grammar.clone();

    let error = grammar.try_normalize().expect_err("mismatch is refused");

    match error {
        GrammarError::SymbolCategoryMismatch {
            symbol: found,
            referencing_rule,
            referenced_as: found_reference,
            defined_as: found_definition,
        } => {
            assert_eq!(found, SymbolId(symbol));
            assert_eq!(referencing_rule, SymbolId(1));
            assert_eq!(found_reference, referenced_as);
            assert_eq!(found_definition, defined_as);
        }
        other => panic!("expected SymbolCategoryMismatch, got {other:?}"),
    }
    assert_eq!(grammar, before, "refusal must not mutate the grammar");
}

#[test]
fn test_normalize_rule_owner_named_as_terminal_is_refused() {
    assert_refused(vec![Symbol::Terminal(SymbolId(3))], 3, "terminal", "rule");
}

#[test]
fn test_normalize_token_named_as_nonterminal_is_refused() {
    assert_refused(
        vec![Symbol::NonTerminal(SymbolId(2))],
        2,
        "nonterminal",
        "token",
    );
}

#[test]
fn test_normalize_external_named_as_nonterminal_is_refused() {
    assert_refused(
        vec![Symbol::NonTerminal(SymbolId(4))],
        4,
        "nonterminal",
        "external token",
    );
}

#[test]
fn test_normalize_nested_mismatch_is_refused() {
    assert_refused(
        vec![Symbol::Repeat(Box::new(Symbol::Choice(vec![
            Symbol::Terminal(SymbolId(2)),
            Symbol::Sequence(vec![Symbol::NonTerminal(SymbolId(2))]),
        ])))],
        2,
        "nonterminal",
        "token",
    );
}

#[test]
fn test_first_follow_reports_mismatch_instead_of_empty_first_set() {
    // Downstream witness: without admission the token named as a
    // nonterminal contributes an empty FIRST set and the start derives
    // nothing, while every builder reports success.
    let grammar = base(vec![
        Symbol::NonTerminal(SymbolId(4)),
        Symbol::Terminal(SymbolId(2)),
    ]);

    let error = FirstFollowSets::compute(&grammar).expect_err("mismatch reaches the caller");

    assert!(
        error.to_string().contains("external token"),
        "expected the category mismatch, got {error}"
    );
}

#[test]
fn test_normalize_matching_and_dual_use_references_are_admitted() {
    // Each category through its own variant, plus the admitted dual-use
    // shape: one ID that is both a token and a rule owner may be named
    // either way.
    let mut grammar = base(vec![
        Symbol::Terminal(SymbolId(2)),
        Symbol::NonTerminal(SymbolId(3)),
        Symbol::External(SymbolId(4)),
        Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(5)))),
        Symbol::NonTerminal(SymbolId(5)),
    ]);
    grammar.tokens.insert(SymbolId(5), token("dual"));
    grammar.add_rule(rule(5, vec![Symbol::Terminal(SymbolId(2))], 2));

    grammar
        .try_normalize()
        .expect("matching references normalize");
    grammar.validate().expect("normalized grammar validates");
}

/// A bucket key alone does not make a symbol a rule owner: only a rule
/// whose own `lhs` is the symbol does. These grammars carry a key for the
/// token or external token with no such rule behind it.
fn phantom_owner_cases() -> Vec<(&'static str, Grammar, u16, &'static str)> {
    let mut empty_token_bucket = base(vec![Symbol::NonTerminal(SymbolId(2))]);
    empty_token_bucket.rules.entry(SymbolId(2)).or_default();

    let mut empty_external_bucket = base(vec![Symbol::NonTerminal(SymbolId(4))]);
    empty_external_bucket.rules.entry(SymbolId(4)).or_default();

    let mut foreign_bucket = base(vec![Symbol::NonTerminal(SymbolId(2))]);
    foreign_bucket
        .rules
        .entry(SymbolId(2))
        .or_default()
        .push(rule(3, vec![Symbol::Terminal(SymbolId(2))], 2));

    vec![
        ("empty token bucket", empty_token_bucket, 2, "token"),
        (
            "empty external bucket",
            empty_external_bucket,
            4,
            "external token",
        ),
        ("bucket holding another owner", foreign_bucket, 2, "token"),
    ]
}

#[test]
fn test_normalize_bucket_key_without_owned_rule_is_refused_on_first_call() {
    for (label, mut grammar, symbol, defined_as) in phantom_owner_cases() {
        let before = grammar.clone();

        let error = grammar
            .try_normalize()
            .expect_err("a key without an owned rule is not a rule owner");

        assert!(
            matches!(
                error,
                GrammarError::SymbolCategoryMismatch {
                    symbol: found,
                    referenced_as: "nonterminal",
                    defined_as: found_definition,
                    ..
                } if found == SymbolId(symbol) && found_definition == defined_as
            ),
            "{label}: expected SymbolCategoryMismatch, got {error:?}"
        );
        assert_eq!(grammar, before, "{label}: refusal must not mutate");
    }
}

#[test]
fn test_first_follow_refuses_bucket_key_without_owned_rule() {
    for (label, grammar, _, defined_as) in phantom_owner_cases() {
        let error = FirstFollowSets::compute(&grammar)
            .expect_err("a key without an owned rule is not a rule owner");

        assert!(
            error.to_string().contains(defined_as),
            "{label}: expected the category mismatch, got {error}"
        );
    }
}

#[test]
fn test_normalize_rule_owner_under_foreign_key_named_as_terminal_is_refused() {
    // Rule owner 6 lives only under bucket key 7. It is still a rule owner,
    // so naming it as a terminal is a mismatch on the first call.
    let mut grammar = base(vec![Symbol::Terminal(SymbolId(6))]);
    grammar.rules.entry(SymbolId(7)).or_default().push(rule(
        6,
        vec![Symbol::Terminal(SymbolId(2))],
        2,
    ));
    let before = grammar.clone();

    let error = grammar.try_normalize().expect_err("mismatch is refused");

    assert!(
        matches!(
            error,
            GrammarError::SymbolCategoryMismatch {
                symbol: SymbolId(6),
                referenced_as: "terminal",
                defined_as: "rule",
                ..
            }
        ),
        "expected SymbolCategoryMismatch, got {error:?}"
    );
    assert_eq!(grammar, before);
}

#[test]
fn test_normalize_helper_avoids_rule_owner_stored_under_foreign_key() {
    // #978: rule owner 1007 lives under bucket key 7. The allocator's first
    // candidate is the maximum occupied ID plus 1000; if only the key
    // counted as occupied, the optional's helper would be 1007 and absorb
    // the unrelated production, putting token 2 in FIRST(start).
    let mut grammar = base(vec![Symbol::Optional(Box::new(Symbol::External(
        SymbolId(4),
    )))]);
    grammar.rules.entry(SymbolId(7)).or_default().push(rule(
        1007,
        vec![Symbol::Terminal(SymbolId(2))],
        2,
    ));

    let before = FirstFollowSets::compute(&grammar).expect("first/follow");
    let first_before: Vec<usize> = before
        .first(SymbolId(1))
        .expect("start has a FIRST set")
        .ones()
        .collect();

    grammar.try_normalize().expect("normalizes");

    let after = FirstFollowSets::compute(&grammar).expect("first/follow");
    let first_after: Vec<usize> = after
        .first(SymbolId(1))
        .expect("start has a FIRST set")
        .ones()
        .collect();
    let owned_by_1007 = grammar
        .all_rules()
        .filter(|rule| rule.lhs == SymbolId(1007))
        .count();

    assert_eq!(
        owned_by_1007, 1,
        "a helper took an existing rule owner's ID"
    );
    assert_eq!(
        first_before,
        vec![4],
        "only the external starts the optional"
    );
    assert_eq!(first_after, vec![4]);
}
