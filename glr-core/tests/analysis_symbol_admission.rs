//! An executable terminal must have its own terminal column (#1059).
use adze_glr_core::{
    FirstFollowSets, GLRError, build_lr1_automaton, lib_v2::build_lr1_automaton_v2,
};
use adze_ir::{ExternalToken, Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};

fn add(g: &mut Grammar, lhs: u16, rhs: Vec<Symbol>) {
    g.add_rule(Rule {
        lhs: SymbolId(lhs),
        rhs,
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(lhs),
    });
}

fn token(name: &str) -> Token {
    Token {
        name: name.into(),
        pattern: TokenPattern::String(name.into()),
        fragile: false,
    }
}

fn grammar(reference: Symbol) -> Grammar {
    let mut g = Grammar::new("executable_categories".into());
    g.tokens.insert(SymbolId(2), token("label"));
    g.tokens.insert(SymbolId(3), token("x"));
    g.set_start_symbol(SymbolId(1));
    add(&mut g, 1, vec![reference]);
    add(&mut g, 2, vec![Symbol::Terminal(SymbolId(3))]);
    g
}

fn refused<T>(result: Result<T, GLRError>, detail: &str) {
    let Err(error) = result else {
        panic!("accepted an invalid symbol: {detail}");
    };
    let message = error.to_string();
    assert!(
        matches!(error, GLRError::InvalidSymbolState { .. }),
        "{message}"
    );
    for expected in ["executable_categories", "rule 1", detail] {
        assert!(
            message.contains(expected),
            "missing {expected} in {message}"
        );
    }
}

#[test]
fn a_disjoint_rule_and_its_external_column_are_required() {
    let mut g = grammar(Symbol::NonTerminal(SymbolId(2)));
    g.externals.push(ExternalToken {
        name: "shadow".into(),
        symbol_id: SymbolId(2),
    });
    let error = FirstFollowSets::compute(&g).expect_err("input and goto cannot share a column");
    assert!(
        matches!(&error, GLRError::InvalidSymbolState { operation } if operation.contains("symbol 2") && operation.contains("external"))
    );
}

#[test]
fn eof_is_reserved_even_when_a_lexer_token_is_not_referenced() {
    let mut g = grammar(Symbol::NonTerminal(SymbolId(2)));
    let mut external = g.clone();
    g.tokens.insert(SymbolId(0), token("unused"));
    external.externals.push(ExternalToken {
        name: "eof".into(),
        symbol_id: SymbolId(0),
    });
    for mut g in [g, external] {
        let before = g.clone();
        let error = FirstFollowSets::compute_normalized(&mut g).expect_err("lexer cannot emit EOF");
        assert_eq!(g, before);
        assert!(
            matches!(&error, GLRError::InvalidSymbolState { operation } if operation.contains("EOF"))
        );
    }
}

#[test]
fn rule_only_mismatches_keep_the_existing_typed_grammar_error() {
    let mut g = grammar(Symbol::Terminal(SymbolId(2)));
    g.tokens.shift_remove(&SymbolId(2));
    assert!(matches!(
        FirstFollowSets::compute(&g),
        Err(GLRError::GrammarError(
            adze_ir::GrammarError::SymbolCategoryMismatch {
                symbol: SymbolId(2),
                referencing_rule: SymbolId(1),
                referenced_as: "terminal",
                defined_as: "rule",
            }
        ))
    ));
}

#[test]
fn a_rule_owner_cannot_supply_a_terminal_column() {
    let g = grammar(Symbol::Terminal(SymbolId(2)));
    refused(FirstFollowSets::compute(&g), "symbol 2");
}

#[test]
fn a_reserved_eof_bit_cannot_be_input() {
    for symbol in [Symbol::Terminal(SymbolId(0)), Symbol::External(SymbolId(0))] {
        refused(FirstFollowSets::compute(&grammar(symbol)), "EOF");
    }
}

#[test]
fn admission_precedes_helper_expansion_and_is_atomic() {
    let mut g = grammar(Symbol::Optional(Box::new(Symbol::Choice(vec![
        Symbol::Terminal(SymbolId(3)),
        Symbol::RepeatOne(Box::new(Symbol::Sequence(vec![Symbol::Repeat(Box::new(
            Symbol::Terminal(SymbolId(2)),
        ))]))),
    ]))));
    let before = g.clone();
    let result = FirstFollowSets::compute_normalized(&mut g);
    assert_eq!(
        g, before,
        "compiler admission cannot leave helper rules behind"
    );
    refused(result, "symbol 2");
}

#[test]
fn table_construction_rechecks_the_actual_grammar() {
    let ff = FirstFollowSets::compute(&grammar(Symbol::NonTerminal(SymbolId(2)))).unwrap();
    for (symbol, detail) in [
        (Symbol::Terminal(SymbolId(2)), "symbol 2"),
        (Symbol::Terminal(SymbolId(0)), "EOF"),
    ] {
        let g = grammar(symbol);
        refused(build_lr1_automaton(&g, &ff), detail);
        refused(build_lr1_automaton_v2(&g, &ff), detail);
    }
}

#[test]
fn unused_token_metadata_does_not_change_a_rule_reference() {
    let mut g = grammar(Symbol::NonTerminal(SymbolId(2)));
    let ff = FirstFollowSets::compute_normalized(&mut g).unwrap();
    assert!(ff.first(SymbolId(1)).unwrap().contains(3));
    let table = build_lr1_automaton(&g, &ff).unwrap();
    assert!(!table.is_terminal(SymbolId(2)));
    assert!(table.is_terminal(SymbolId(3)));
}

#[test]
fn token_metadata_may_identify_an_external_scanner_token() {
    let mut g = grammar(Symbol::External(SymbolId(3)));
    g.externals.push(ExternalToken {
        name: "x".into(),
        symbol_id: SymbolId(3),
    });
    let ff = FirstFollowSets::compute_normalized(&mut g).unwrap();
    assert!(ff.first(SymbolId(1)).unwrap().contains(3));
    let table = build_lr1_automaton(&g, &ff).unwrap();
    assert!(table.is_terminal(SymbolId(3)));
}
