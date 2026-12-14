//! Unknown-symbol diagnostics name the referencing rule and grammar (#1130).
//!
//! `Grammar::validate` used to report a dangling reference as a bare
//! `Unresolved symbol reference: Symbol(99)`, giving the author no hint
//! about which rule or grammar contains the mistake. These tests pin the
//! corrected behavior: the error still fails closed, but it now carries
//! the referencing rule (with its registered name when known), the
//! grammar name, and the author's intended spelling when the producer
//! retained it. Source spans are deliberately out of scope: `Rule`
//! retains no source location (tracked follow-up).

use adze_ir::builder::GrammarBuilder;
use adze_ir::{Grammar, GrammarError, ProductionId, Rule, Symbol, SymbolId};

#[test]
fn unknown_rule_reference_names_rule_grammar_and_intended_spelling() {
    // Nearby-authored typo: `expr` references `typo`, which has no rule.
    let g = GrammarBuilder::new("calc")
        .token("NUMBER", r"\d+")
        .rule("expr", vec!["NUMBER", "typo"])
        .start("expr")
        .build();

    let err = g.validate().expect_err("dangling reference must fail");
    match err {
        GrammarError::UnresolvedSymbolInRule {
            symbol_name,
            referencing_rule_name,
            grammar,
            ..
        } => {
            assert_eq!(symbol_name.as_deref(), Some("typo"));
            assert_eq!(referencing_rule_name.as_deref(), Some("expr"));
            assert_eq!(grammar, "calc");
        }
        other => panic!("expected UnresolvedSymbolInRule, got {other:?}"),
    }

    let msg = format!("{}", g.validate().unwrap_err());
    assert!(
        msg.contains("Unresolved symbol reference"),
        "keeps the searchable prefix, got: {msg}"
    );
    assert!(
        msg.contains("'expr'"),
        "names the referencing rule, got: {msg}"
    );
    assert!(
        msg.contains("'typo'"),
        "names the intended spelling, got: {msg}"
    );
    assert!(msg.contains("'calc'"), "names the grammar, got: {msg}");
}

#[test]
fn unknown_symbol_without_recorded_names_still_names_rule_and_grammar() {
    // Hand-built grammars may retain no names at all; the diagnostic must
    // still locate the mistake by rule ID and grammar name.
    let mut g = Grammar::new("handbuilt".into());
    g.add_rule(Rule {
        lhs: SymbolId(1),
        rhs: vec![Symbol::NonTerminal(SymbolId(99))],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(0),
    });

    let err = g.validate().expect_err("dangling reference must fail");
    match err {
        GrammarError::UnresolvedSymbolInRule {
            symbol,
            symbol_name,
            referencing_rule,
            referencing_rule_name,
            grammar,
            ..
        } => {
            assert_eq!(symbol, SymbolId(99));
            assert_eq!(symbol_name, None);
            assert_eq!(referencing_rule, SymbolId(1));
            assert_eq!(referencing_rule_name, None);
            assert_eq!(grammar, "handbuilt");
        }
        other => panic!("expected UnresolvedSymbolInRule, got {other:?}"),
    }

    let msg = format!("{}", g.validate().unwrap_err());
    assert!(msg.contains("Symbol(99)"), "got: {msg}");
    assert!(msg.contains("Symbol(1)"), "got: {msg}");
    assert!(msg.contains("'handbuilt'"), "got: {msg}");
}

#[test]
fn unknown_symbol_inside_nested_wrappers_attributes_referencing_rule() {
    // Wrappers must thread the referencing rule through, not lose it.
    let mut g = Grammar::new("wrapped".into());
    g.rule_names.insert(SymbolId(1), "expr".into());
    g.add_rule(Rule {
        lhs: SymbolId(1),
        rhs: vec![Symbol::Optional(Box::new(Symbol::Repeat(Box::new(
            Symbol::NonTerminal(SymbolId(77)),
        ))))],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(0),
    });

    let err = g
        .validate()
        .expect_err("nested dangling reference must fail");
    match err {
        GrammarError::UnresolvedSymbolInRule {
            symbol,
            referencing_rule,
            referencing_rule_name,
            grammar,
            ..
        } => {
            assert_eq!(symbol, SymbolId(77));
            assert_eq!(referencing_rule, SymbolId(1));
            assert_eq!(referencing_rule_name.as_deref(), Some("expr"));
            assert_eq!(grammar, "wrapped");
        }
        other => panic!("expected UnresolvedSymbolInRule, got {other:?}"),
    }
}

#[test]
fn unknown_external_names_referencing_rule_and_grammar() {
    let mut g = Grammar::new("scanner".into());
    g.rule_names.insert(SymbolId(1), "block".into());
    g.add_rule(Rule {
        lhs: SymbolId(1),
        rhs: vec![Symbol::External(SymbolId(50))],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(0),
    });

    let err = g.validate().expect_err("dangling external must fail");
    match err {
        GrammarError::UnresolvedExternalSymbolInRule {
            symbol,
            referencing_rule,
            referencing_rule_name,
            grammar,
            ..
        } => {
            assert_eq!(symbol, SymbolId(50));
            assert_eq!(referencing_rule, SymbolId(1));
            assert_eq!(referencing_rule_name.as_deref(), Some("block"));
            assert_eq!(grammar, "scanner");
        }
        other => panic!("expected UnresolvedExternalSymbolInRule, got {other:?}"),
    }

    let msg = format!("{}", g.validate().unwrap_err());
    assert!(
        msg.contains("Unresolved external symbol reference"),
        "got: {msg}"
    );
    assert!(msg.contains("'block'"), "got: {msg}");
    assert!(msg.contains("'scanner'"), "got: {msg}");
}

#[test]
fn valid_grammar_control_still_passes() {
    let g = GrammarBuilder::new("calc_ok")
        .token("NUMBER", r"\d+")
        .rule("expr", vec!["NUMBER"])
        .start("expr")
        .build();
    assert!(g.validate().is_ok());
}

#[test]
fn unresolved_declared_start_still_fails_closed() {
    // The declared-start path carries no referencing rule; it must remain
    // an error (legacy variant) rather than silently passing.
    let mut g = GrammarBuilder::new("nostart")
        .token("NUMBER", r"\d+")
        .rule("expr", vec!["NUMBER"])
        .start("expr")
        .build();
    g.set_start_symbol(SymbolId(99));
    assert!(g.validate().is_err());
}
