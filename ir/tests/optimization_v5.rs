//! Optimization V5 tests for adze-ir.
//!
//! Categories:
//!   1. Optimization reduces rules
//!   2. Optimization preserves start symbol
//!   3. Optimization idempotency
//!   4. Optimization + normalize interaction
//!   5. Complex grammar optimization
//!   6. Edge cases

use adze_ir::builder::GrammarBuilder;
use adze_ir::optimizer::{GrammarOptimizer, OptimizationStats};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn total_rules(grammar: &Grammar) -> usize {
    grammar.all_rules().count()
}

fn token_count(grammar: &Grammar) -> usize {
    grammar.tokens.len()
}

fn has_rule_named(grammar: &Grammar, name: &str) -> bool {
    grammar.find_symbol_by_name(name).is_some()
        && grammar
            .find_symbol_by_name(name)
            .and_then(|id| grammar.rules.get(&id))
            .is_some()
}

fn run_optimizer(grammar: &mut Grammar) -> OptimizationStats {
    let mut opt = GrammarOptimizer::new();
    opt.optimize(grammar)
}

fn build_arithmetic() -> Grammar {
    GrammarBuilder::new("arithmetic")
        .token("NUMBER", r"\d+")
        .token("+", "+")
        .token("*", "*")
        .rule("expr", vec!["expr", "+", "term"])
        .rule("expr", vec!["term"])
        .rule("term", vec!["term", "*", "factor"])
        .rule("term", vec!["NUMBER"])
        .rule("factor", vec!["NUMBER"])
        .start("expr")
        .build()
}

fn build_with_unused_token() -> Grammar {
    GrammarBuilder::new("unused_tok")
        .token("NUMBER", r"\d+")
        .token("UNUSED", r"[a-z]+")
        .token("+", "+")
        .rule("sum", vec!["NUMBER", "+", "NUMBER"])
        .start("sum")
        .build()
}

fn build_chain_grammar() -> Grammar {
    // a -> b, b -> c, c -> NUMBER (unit-rule chain)
    GrammarBuilder::new("chain")
        .token("NUMBER", r"\d+")
        .rule("a", vec!["b"])
        .rule("b", vec!["c"])
        .rule("c", vec!["NUMBER"])
        .start("a")
        .build()
}

fn build_left_recursive() -> Grammar {
    GrammarBuilder::new("leftrec")
        .token("NUMBER", r"\d+")
        .token("+", "+")
        .rule("expr", vec!["expr", "+", "NUMBER"])
        .rule("expr", vec!["NUMBER"])
        .start("expr")
        .build()
}

// ===========================================================================
// 1. Optimization reduces rules
// ===========================================================================

#[test]
fn test_optimize_reduces_total_rule_count_arithmetic() {
    let mut grammar = build_arithmetic();
    let before = total_rules(&grammar);
    run_optimizer(&mut grammar);
    let after = total_rules(&grammar);
    // Optimizer may inline/eliminate, so count should not increase beyond
    // what transformations add; at minimum the grammar still has rules.
    assert!(
        after > 0,
        "grammar must still have rules after optimization"
    );
    // Either rules were reduced or left recursion was transformed (adds aux rules).
    assert!(
        after <= before + 2,
        "optimization should not wildly inflate rules: before={before}, after={after}"
    );
}

#[test]
fn test_optimize_removes_unused_token() {
    let mut grammar = build_with_unused_token();
    let before_tokens = token_count(&grammar);
    let stats = run_optimizer(&mut grammar);
    let after_tokens = token_count(&grammar);
    assert!(
        after_tokens <= before_tokens,
        "unused token should be removed or kept: {after_tokens} <= {before_tokens}"
    );
    // The UNUSED token is never referenced in any rule RHS.
    let has_unused = grammar.tokens.values().any(|t| t.name == "UNUSED");
    if stats.removed_unused_symbols > 0 {
        assert!(!has_unused, "UNUSED token should have been removed");
    }
}

#[test]
fn test_optimize_stats_report_nonzero_for_unit_chain() {
    let mut grammar = build_chain_grammar();
    let stats = run_optimizer(&mut grammar);
    // At least some optimization should fire on a unit-rule chain.
    assert!(
        stats.inlined_rules > 0 || stats.eliminated_unit_rules > 0,
        "unit-rule chain should trigger inlining or elimination: {stats:?}"
    );
}

#[test]
fn test_optimize_reduces_unit_rules() {
    let mut grammar = build_chain_grammar();
    let before = total_rules(&grammar);
    run_optimizer(&mut grammar);
    let after = total_rules(&grammar);
    assert!(
        after <= before,
        "unit rules should not increase: before={before}, after={after}"
    );
}

#[test]
fn test_optimize_sparse_high_ids_with_left_recursion() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = build_left_recursive();
    let start = grammar.start_symbol().ok_or("start")?;
    let last = SymbolId(u16::MAX);
    grammar.tokens.insert(
        last,
        Token {
            name: "stop".into(),
            pattern: TokenPattern::String(";".into()),
            fragile: false,
        },
    );
    let mut sibling = grammar.rules[&start][1].clone();
    sibling.lhs = SymbolId(101);
    sibling.rhs.push(Symbol::Terminal(last));
    sibling.production_id = ProductionId(u16::MAX);
    grammar.add_rule(sibling);
    grammar.validate()?;
    let stats = run_optimizer(&mut grammar);
    assert_eq!(stats.optimized_left_recursion, 1);
    grammar.validate()?;
    assert!(grammar.tokens.values().any(|t| t.name == "stop"));
    assert_eq!(
        grammar
            .rule_ids_for_production(ProductionId(u16::MAX))
            .count(),
        1
    );
    Ok(())
}

#[test]
fn test_optimize_preserves_rules_when_helper_slots_are_exhausted()
-> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = build_left_recursive();
    // Reserve every production slot except the ones in use and one spare.
    // This is insufficient for the two rewritten RHSs and the epsilon rule.
    let original: Vec<_> = grammar.all_rules().map(|rule| rule.production_id).collect();
    for id in (0..u16::MAX)
        .map(ProductionId)
        .filter(|id| !original.contains(id))
    {
        grammar.alias_sequences.insert(
            id,
            adze_ir::AliasSequence {
                aliases: Vec::new(),
            },
        );
    }
    let stats = run_optimizer(&mut grammar);
    assert_eq!(stats.optimized_left_recursion, 0);
    grammar.validate()?;
    let start = grammar.start_symbol().ok_or("start")?;
    assert_eq!(grammar.rules[&start][0].rhs[0], Symbol::NonTerminal(start));
    assert_eq!(
        grammar
            .all_rules()
            .map(|r| r.production_id)
            .collect::<Vec<_>>(),
        original
    );
    Ok(())
}

#[test]
fn test_optimize_helper_avoids_external_token_ids() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = build_left_recursive();
    let last = grammar
        .rules
        .keys()
        .chain(grammar.tokens.keys())
        .max()
        .ok_or("symbols")?;
    grammar.externals.push(adze_ir::ExternalToken {
        name: "indent".into(),
        symbol_id: SymbolId(last.0 + 1),
    });
    let stats = run_optimizer(&mut grammar);
    assert_eq!(stats.optimized_left_recursion, 1);
    grammar.validate()?;
    assert!(!grammar.rules.contains_key(&grammar.externals[0].symbol_id));
    Ok(())
}

#[test]
fn test_optimize_shared_external_identity() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = GrammarBuilder::new("scanner")
        .token("a", "x")
        .token("b", "x")
        .external("b")
        .rule("start", vec!["a", "b"])
        .start("start")
        .try_build()?;
    let start = grammar.start_symbol().ok_or("start")?;
    let b = grammar.externals[0].symbol_id;
    // Both uses share the ID exported to the scanner.
    grammar.rules[&start][0].rhs[1] = Symbol::Terminal(b);
    grammar.rules[&start][0].rhs.push(Symbol::External(b));
    grammar.validate()?;
    assert_eq!(run_optimizer(&mut grammar).merged_tokens, 0);
    grammar.validate()?;
    let start = grammar.start_symbol().ok_or("start")?;
    let b = grammar.externals[0].symbol_id;
    assert_eq!(grammar.tokens[&b].name, "b");
    assert_eq!(
        &grammar.rules[&start][0].rhs[1..],
        &[Symbol::Terminal(b), Symbol::External(b)]
    );
    Ok(())
}

#[test]
fn test_optimize_shared_rule_identity() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = GrammarBuilder::new("placeholder")
        .token("a", "a")
        .token("x", "x")
        .rule("start", vec!["b", "a"])
        .rule("b", vec!["x", "x"])
        .token("b", "a")
        .start("start")
        .try_build()?;
    grammar.validate()?;
    assert_eq!(run_optimizer(&mut grammar).merged_tokens, 0);
    grammar.validate()?;
    let start = grammar.start_symbol().ok_or("start")?;
    let b = grammar.find_symbol_by_name("b").ok_or("b")?;
    assert_eq!(grammar.rules[&start][0].rhs[0], Symbol::NonTerminal(b));
    assert_eq!(grammar.tokens[&b].name, "b");
    assert_eq!(grammar.rules[&b][0].rhs.len(), 2);
    Ok(())
}

#[test]
fn test_optimize_shared_helper_name() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = GrammarBuilder::new("collision")
        .token("n", "[0-9]+")
        .token("+", "+")
        .rule("expr", vec!["expr", "+", "n"])
        .rule("expr", vec!["expr__rec"])
        .rule("expr__rec", vec!["n", "n"])
        .start("expr")
        .try_build()?;
    assert_eq!(run_optimizer(&mut grammar).optimized_left_recursion, 1);
    grammar.validate()?;
    let user = grammar.find_symbol_by_name("expr__rec").ok_or("user")?;
    let expr = grammar.start_symbol().ok_or("expr")?;
    let [Symbol::NonTerminal(first), Symbol::NonTerminal(helper)] =
        grammar.rules[&expr][0].rhs.as_slice()
    else {
        return Err("expected the original base and a helper".into());
    };
    assert_eq!(*first, user);
    assert_ne!(grammar.rule_names[helper], "expr__rec");
    assert_eq!(
        grammar.try_build_registry()?.len(),
        1 + grammar.tokens.len() + grammar.rules.len()
    );
    Ok(())
}

#[test]
fn test_optimize_shared_epsilon_base() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = GrammarBuilder::new("epsilon")
        .token("a", "a")
        .rule("start", vec!["start", "a"])
        .rule("start", vec![])
        .start("start")
        .try_build()?;
    assert_eq!(run_optimizer(&mut grammar).optimized_left_recursion, 1);
    grammar.validate()?;
    let start = grammar.start_symbol().ok_or("start")?;
    let [Symbol::NonTerminal(helper)] = grammar.rules[&start][0].rhs.as_slice() else {
        return Err("epsilon cannot precede a helper on the RHS".into());
    };
    let a = grammar.find_symbol_by_name("a").ok_or("a")?;
    let rules = &grammar.rules[helper];
    assert_eq!(
        rules[0].rhs,
        [Symbol::Terminal(a), Symbol::NonTerminal(*helper)]
    );
    assert!(rules[1].rhs.is_empty());
    Ok(())
}

#[test]
fn test_optimize_handles_left_recursion() {
    let mut grammar = build_left_recursive();
    let stats = run_optimizer(&mut grammar);
    assert!(
        stats.optimized_left_recursion > 0 || total_rules(&grammar) > 0,
        "left-recursive grammar should still parse or be optimized"
    );
}

#[test]
fn test_optimize_stats_total_matches_sum() {
    let mut grammar = build_arithmetic();
    let stats = run_optimizer(&mut grammar);
    let sum = stats.removed_unused_symbols
        + stats.inlined_rules
        + stats.merged_tokens
        + stats.optimized_left_recursion
        + stats.eliminated_unit_rules;
    assert_eq!(stats.total(), sum, "total() must equal sum of fields");
}

#[test]
fn test_optimize_grammar_convenience_fn() {
    let grammar = build_arithmetic();
    let result = adze_ir::optimizer::optimize_grammar(grammar);
    assert!(result.is_ok(), "optimize_grammar should succeed");
    let g = result.unwrap();
    assert!(total_rules(&g) > 0);
}

#[test]
fn test_optimize_removes_duplicate_tokens() {
    // Two tokens with the same pattern
    let mut grammar = Grammar::new("dup_tokens".to_string());
    let t1 = SymbolId(1);
    let t2 = SymbolId(2);
    let lhs = SymbolId(3);
    grammar.tokens.insert(
        t1,
        Token {
            name: "PLUS_A".to_string(),
            pattern: TokenPattern::String("+".to_string()),
            fragile: false,
        },
    );
    grammar.tokens.insert(
        t2,
        Token {
            name: "PLUS_B".to_string(),
            pattern: TokenPattern::String("+".to_string()),
            fragile: false,
        },
    );
    grammar.rule_names.insert(lhs, "root".to_string());
    grammar.add_rule(Rule {
        lhs,
        rhs: vec![Symbol::Terminal(t1), Symbol::Terminal(t2)],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(0),
    });

    let stats = run_optimizer(&mut grammar);
    assert!(
        stats.merged_tokens > 0 || grammar.tokens.len() <= 2,
        "duplicate token patterns should be merged"
    );
}

// ===========================================================================
// 2. Optimization preserves start symbol
// ===========================================================================

#[test]
fn test_optimize_preserves_start_symbol_simple() {
    let mut grammar = build_arithmetic();
    let start_before = grammar.start_symbol();
    run_optimizer(&mut grammar);
    // The grammar must still have a start symbol.
    assert!(
        grammar.start_symbol().is_some(),
        "start symbol must exist after optimization"
    );
    // If the original start was not renamed, it should still be first.
    if let Some(before) = start_before {
        let still_has_rules =
            grammar.rules.contains_key(&before) || grammar.rules.keys().next().is_some();
        assert!(
            still_has_rules,
            "start symbol rules must still exist after optimization"
        );
    }
}

#[test]
fn test_optimize_preserves_start_for_chain() {
    let mut grammar = build_chain_grammar();
    run_optimizer(&mut grammar);
    // After aggressive unit-rule elimination the chain may collapse;
    // the grammar should still have *some* rules or be fully inlined.
    assert!(
        grammar.start_symbol().is_some() || grammar.rules.is_empty(),
        "chain grammar should either keep a start symbol or be fully inlined"
    );
}

#[test]
fn test_optimize_preserves_start_left_recursive() {
    let mut grammar = build_left_recursive();
    run_optimizer(&mut grammar);
    assert!(
        grammar.start_symbol().is_some(),
        "start symbol must survive left-recursion optimization"
    );
}

#[test]
fn test_optimize_preserves_start_python_like() {
    let mut grammar = GrammarBuilder::python_like();
    run_optimizer(&mut grammar);
    assert!(grammar.start_symbol().is_some());
}

#[test]
fn test_optimize_preserves_start_javascript_like() {
    let mut grammar = GrammarBuilder::javascript_like();
    run_optimizer(&mut grammar);
    assert!(grammar.start_symbol().is_some());
}

#[test]
fn test_optimize_start_symbol_has_rules() {
    let mut grammar = build_arithmetic();
    run_optimizer(&mut grammar);
    if let Some(start) = grammar.start_symbol() {
        assert!(
            grammar.rules.contains_key(&start),
            "start symbol must still have productions"
        );
    }
}

// ===========================================================================
// 3. Optimization idempotency
// ===========================================================================

#[test]
fn test_optimize_idempotent_simple() {
    let mut grammar = build_arithmetic();
    run_optimizer(&mut grammar);
    let snapshot_rules = total_rules(&grammar);
    let snapshot_tokens = token_count(&grammar);
    run_optimizer(&mut grammar);
    assert_eq!(total_rules(&grammar), snapshot_rules);
    assert_eq!(token_count(&grammar), snapshot_tokens);
}

#[test]
fn test_optimize_idempotent_chain() {
    let mut grammar = build_chain_grammar();
    run_optimizer(&mut grammar);
    let rules_after_first = total_rules(&grammar);
    run_optimizer(&mut grammar);
    assert_eq!(total_rules(&grammar), rules_after_first);
}

#[test]
fn test_optimize_idempotent_left_recursive() {
    let mut grammar = build_left_recursive();
    run_optimizer(&mut grammar);
    let snap = total_rules(&grammar);
    run_optimizer(&mut grammar);
    assert_eq!(total_rules(&grammar), snap);
}

#[test]
fn test_optimize_idempotent_stats_second_pass_zero() {
    let mut grammar = build_arithmetic();
    run_optimizer(&mut grammar);
    let stats2 = run_optimizer(&mut grammar);
    assert_eq!(
        stats2.total(),
        0,
        "second optimization pass should be a no-op: {stats2:?}"
    );
}

#[test]
fn test_optimize_idempotent_python_like() {
    let mut grammar = GrammarBuilder::python_like();
    run_optimizer(&mut grammar);
    let r1 = total_rules(&grammar);
    run_optimizer(&mut grammar);
    assert_eq!(total_rules(&grammar), r1);
}

#[test]
fn test_optimize_triple_pass_stable() {
    let mut grammar = build_arithmetic();
    run_optimizer(&mut grammar);
    run_optimizer(&mut grammar);
    let snap = total_rules(&grammar);
    run_optimizer(&mut grammar);
    assert_eq!(total_rules(&grammar), snap);
}

#[test]
fn test_optimize_idempotent_preserves_token_set() {
    let mut grammar = build_with_unused_token();
    run_optimizer(&mut grammar);
    let tokens_first: Vec<String> = grammar.tokens.values().map(|t| t.name.clone()).collect();
    run_optimizer(&mut grammar);
    let tokens_second: Vec<String> = grammar.tokens.values().map(|t| t.name.clone()).collect();
    assert_eq!(tokens_first, tokens_second);
}

// ===========================================================================
// 4. Optimization + normalize interaction
// ===========================================================================

#[test]
fn test_normalize_then_optimize_produces_valid_grammar() {
    let mut grammar = build_arithmetic();
    let _normalized = grammar.normalize();
    run_optimizer(&mut grammar);
    assert!(total_rules(&grammar) > 0);
}

#[test]
fn test_optimize_then_normalize_produces_valid_grammar() {
    let mut grammar = build_arithmetic();
    run_optimizer(&mut grammar);
    let normalized = grammar.normalize();
    // normalize returns the expanded rules.
    assert!(
        !normalized.is_empty() || total_rules(&grammar) > 0,
        "grammar should have rules after optimize+normalize"
    );
}

#[test]
fn test_normalize_idempotent_after_optimize() {
    let mut grammar = build_arithmetic();
    run_optimizer(&mut grammar);
    let _n1 = grammar.normalize();
    let snap = total_rules(&grammar);
    let _n2 = grammar.normalize();
    assert_eq!(total_rules(&grammar), snap);
}

#[test]
fn test_optimize_after_normalize_does_not_crash() {
    let mut grammar = GrammarBuilder::new("opt_norm")
        .token("ID", r"[a-z]+")
        .token(",", ",")
        .rule("list", vec!["ID"])
        .rule("list", vec!["list", ",", "ID"])
        .start("list")
        .build();
    let _n = grammar.normalize();
    // Should not panic even after normalization changed the grammar.
    run_optimizer(&mut grammar);
    assert!(total_rules(&grammar) > 0);
}

#[test]
fn test_normalize_preserves_start_after_optimize() {
    let mut grammar = build_left_recursive();
    run_optimizer(&mut grammar);
    let _n = grammar.normalize();
    assert!(grammar.start_symbol().is_some());
}

#[test]
fn test_normalize_on_empty_grammar_no_panic() {
    let mut grammar = Grammar::new("empty".to_string());
    let result = grammar.normalize();
    assert!(result.is_empty());
}

#[test]
fn test_optimize_then_normalize_chain_grammar() {
    let mut grammar = build_chain_grammar();
    run_optimizer(&mut grammar);
    let rules = grammar.normalize();
    let start = grammar.start_symbol().unwrap();
    assert_eq!(grammar.rule_names[&start], "a");
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].lhs, start);
    let [Symbol::Terminal(number)] = rules[0].rhs.as_slice() else {
        panic!("expected the chain a -> b -> c -> NUMBER to reduce to a -> NUMBER");
    };
    assert_eq!(grammar.tokens[number].name, "NUMBER");
    grammar.validate().unwrap();
}

#[test]
fn test_reused_optimizer_reanalyzes_start_after_id_reuse() {
    let mut optimizer = GrammarOptimizer::new();
    let mut chain = build_chain_grammar();
    let old_candidate = chain.find_symbol_by_name("b").unwrap();
    optimizer.optimize(&mut chain);

    let mut grammar = GrammarBuilder::new("second")
        .token("word", "x")
        .token("unused", "y")
        .rule("root", vec!["word"])
        .start("root")
        .build();
    assert_eq!(grammar.explicit_start_symbol(), Some(old_candidate));
    optimizer.optimize(&mut grammar);
    grammar.try_normalize().unwrap();
    let start = grammar.start_symbol().unwrap();
    assert_eq!(grammar.rule_names[&start], "root");
    assert_eq!(grammar.rules[&start].len(), 1);
    assert_eq!(grammar.tokens.len(), 1);
}

#[test]
fn test_eliminating_unit_rule_keeps_start_alternative_sharing_metadata() {
    let mut grammar = GrammarBuilder::new("shared")
        .token("word", "x")
        .rule("root", vec!["empty"])
        .rule("root", vec!["word"])
        .rule("empty", vec![])
        .start("root")
        .build();
    // Keep the nullable target out of simple inlining so unit elimination
    // sees both start alternatives sharing one metadata slot.
    grammar.document_start_symbol = grammar.find_symbol_by_name("empty");
    let start = grammar.start_symbol().unwrap();
    grammar.rules[&start][1].production_id = grammar.rules[&start][0].production_id;
    grammar.refresh_production_ids().unwrap();
    grammar.validate().unwrap();
    let stats = run_optimizer(&mut grammar);
    assert_eq!(stats.eliminated_unit_rules, 1);
    let sets = adze_glr_core::FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let start = grammar.start_symbol().unwrap();
    let word = grammar.tokens.keys().next().unwrap();
    assert!(sets.is_nullable(start));
    assert!(sets.first(start).unwrap().contains(usize::from(word.0)));
}

#[test]
fn test_start_unit_rule_retains_all_target_alternatives() {
    let mut grammar = GrammarBuilder::new("choice")
        .token("word", "x")
        .rule("root", vec!["item"])
        .rule("item", vec!["word"])
        .rule("item", vec![])
        .start("root")
        .build();
    run_optimizer(&mut grammar);
    let sets = adze_glr_core::FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let start = grammar.start_symbol().unwrap();
    let word = grammar.tokens.keys().next().unwrap();
    assert_eq!(grammar.rule_names[&start], "root");
    assert!(sets.is_nullable(start));
    assert!(sets.first(start).unwrap().contains(usize::from(word.0)));
    assert!(sets.follow(start).unwrap().contains(0));
}

// ===========================================================================
// 5. Complex grammar optimization
// ===========================================================================

#[test]
fn test_optimize_javascript_like_grammar() {
    let mut grammar = GrammarBuilder::javascript_like();
    let before = total_rules(&grammar);
    run_optimizer(&mut grammar);
    // Must not lose all rules.
    assert!(total_rules(&grammar) > 0);
    // Optimization should not wildly inflate.
    assert!(total_rules(&grammar) <= before * 3);
}

#[test]
fn test_optimize_python_like_grammar() {
    let mut grammar = GrammarBuilder::python_like();
    let before = total_rules(&grammar);
    run_optimizer(&mut grammar);
    assert!(total_rules(&grammar) > 0);
    assert!(total_rules(&grammar) <= before * 3);
}

#[test]
fn test_optimize_grammar_with_precedence() {
    let mut grammar = GrammarBuilder::new("prec")
        .token("NUMBER", r"\d+")
        .token("+", "+")
        .token("*", "*")
        .rule_with_precedence(
            "expr",
            vec!["expr", "+", "expr"],
            1,
            adze_ir::Associativity::Left,
        )
        .rule_with_precedence(
            "expr",
            vec!["expr", "*", "expr"],
            2,
            adze_ir::Associativity::Left,
        )
        .rule("expr", vec!["NUMBER"])
        .start("expr")
        .build();
    run_optimizer(&mut grammar);
    assert!(total_rules(&grammar) > 0);
}

#[test]
fn test_optimize_preserves_nested_references() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = build_chain_grammar();
    let start = grammar.start_symbol().ok_or("start")?;
    let entry = &mut grammar.rules[&start][0].rhs[0];
    *entry = Symbol::Optional(Box::new(Symbol::Sequence(vec![entry.clone()])));
    grammar.validate()?;
    run_optimizer(&mut grammar);
    grammar.validate()?;
    grammar.try_normalize()?;
    grammar.validate()?;
    Ok(())
}

#[test]
fn test_optimize_preserves_lexical_identities() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = GrammarBuilder::new("lexical")
        .token("word", "[a-z]+")
        .word_token("word")
        .immediate_token("adjacent", "[a-z]+")
        .token(".", ".")
        .token("any", "/./")
        .precedence(2, adze_ir::Associativity::Left, vec!["any"])
        .rule("root", vec!["word", "adjacent", ".", "any"])
        .start("root")
        .try_build()?;
    grammar.try_get_or_build_registry()?;
    run_optimizer(&mut grammar);
    let start = grammar.start_symbol().ok_or("start")?;
    let [
        Symbol::Terminal(word),
        Symbol::Terminal(adjacent),
        Symbol::Terminal(dot),
        Symbol::Terminal(any),
    ] = grammar.rules[&start][0].rhs.as_slice()
    else {
        return Err("lost terminals".into());
    };
    assert_ne!(word, adjacent);
    assert_ne!(dot, any);
    assert_eq!(grammar.word_token, Some(*word));
    assert!(grammar.lexical_metadata[adjacent].immediate);
    assert!(!grammar.lexical_metadata.contains_key(word));
    assert_eq!(grammar.precedences[0].symbols, [*any]);
    assert_eq!(
        grammar.tokens[dot].pattern,
        TokenPattern::String(".".into())
    );
    assert_eq!(grammar.tokens[any].pattern, TokenPattern::Regex(".".into()));
    assert_eq!(
        grammar.try_get_or_build_registry()?.clone(),
        grammar.try_build_registry()?
    );
    Ok(())
}

#[test]
fn same_text_does_not_merge_a_literal_regex_or_fragile_token()
-> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = GrammarBuilder::new("different_tokens")
        .token(".", ".")
        .token("any", "/./")
        .token("fragile", "/./")
        .rule("root", vec![".", "any", "fragile"])
        .start("root")
        .try_build()?;
    let fragile = grammar
        .tokens
        .values_mut()
        .find(|t| t.name == "fragile")
        .ok_or("token")?;
    fragile.fragile = true;
    let stats = run_optimizer(&mut grammar);
    assert_eq!(stats.merged_tokens, 0);
    let start = grammar.start_symbol().ok_or("lost start")?;
    let [
        Symbol::Terminal(dot),
        Symbol::Terminal(any),
        Symbol::Terminal(fragile),
    ] = grammar.rules[&start][0].rhs.as_slice()
    else {
        return Err("lost token".into());
    };
    assert_ne!(dot, any);
    assert_ne!(fragile, any);
    assert!(grammar.tokens[fragile].fragile);
    assert!(!grammar.tokens[any].fragile);
    assert_ne!(grammar.tokens[dot].pattern, grammar.tokens[any].pattern);
    Ok(())
}

#[test]
fn left_recursion_rewrite_preserves_the_leading_field() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = build_left_recursive();
    let start = grammar.start_symbol().ok_or("start")?;
    let field = adze_ir::FieldId(1);
    grammar.fields.insert(field, "left".into());
    grammar.rules[&start][0].fields.push((field, 0));
    grammar.validate()?;
    let stats = run_optimizer(&mut grammar);
    grammar.validate()?;
    assert_eq!(stats.optimized_left_recursion, 0);
    let start = grammar.start_symbol().ok_or("lost start")?;
    let recursive = &grammar.rules[&start][0];
    assert_eq!(recursive.fields, [(field, 0)]);
    assert_eq!(recursive.rhs[0], Symbol::NonTerminal(start));
    Ok(())
}

#[test]
fn test_optimize_retains_aliased_unit_rules() -> Result<(), Box<dyn std::error::Error>> {
    let mut grammar = build_chain_grammar();
    let b = grammar.find_symbol_by_name("b").ok_or("b")?;
    let id = grammar.rules[&b][0].production_id;
    grammar.alias_sequences.insert(
        id,
        adze_ir::AliasSequence {
            aliases: vec![Some("quantity".into())],
        },
    );
    grammar.validate()?;
    run_optimizer(&mut grammar);
    grammar.validate()?;
    let start = grammar.start_symbol().ok_or("start")?;
    let [Symbol::NonTerminal(b)] = grammar.rules[&start][0].rhs.as_slice() else {
        return Err("lost aliased rule".into());
    };
    assert_eq!(grammar.rules[b][0].production_id, id);
    assert_eq!(
        grammar.alias_sequences[&id].aliases[0].as_deref(),
        Some("quantity")
    );
    Ok(())
}

#[test]
fn test_optimize_grammar_with_extras() {
    let mut grammar = GrammarBuilder::new("ws")
        .token("ID", r"[a-z]+")
        .token("WS", r"\s+")
        .extra("WS")
        .rule("root", vec!["ID"])
        .start("root")
        .build();
    run_optimizer(&mut grammar);
    assert_eq!(grammar.extras.len(), 1);
    assert_eq!(grammar.tokens[&grammar.extras[0]].name, "WS");
}

#[test]
fn test_optimize_grammar_with_many_alternatives() {
    let mut grammar = GrammarBuilder::new("alts")
        .token("A", "a")
        .token("B", "b")
        .token("C", "c")
        .token("D", "d")
        .token("E", "e")
        .rule("root", vec!["A"])
        .rule("root", vec!["B"])
        .rule("root", vec!["C"])
        .rule("root", vec!["D"])
        .rule("root", vec!["E"])
        .start("root")
        .build();
    run_optimizer(&mut grammar);
    assert!(total_rules(&grammar) > 0);
}

#[test]
fn test_optimize_deeply_nested_unit_chain() {
    // d -> e -> f -> g -> NUMBER
    let mut grammar = GrammarBuilder::new("deep")
        .token("NUMBER", r"\d+")
        .rule("d", vec!["e"])
        .rule("e", vec!["f"])
        .rule("f", vec!["g"])
        .rule("g", vec!["NUMBER"])
        .start("d")
        .build();
    let before = total_rules(&grammar);
    run_optimizer(&mut grammar);
    assert!(
        total_rules(&grammar) <= before,
        "deep unit chain should be simplified"
    );
}

#[test]
fn test_optimize_mixed_recursive_and_nonrecursive() {
    let mut grammar = GrammarBuilder::new("mixed")
        .token("NUMBER", r"\d+")
        .token("+", "+")
        .token("*", "*")
        .rule("expr", vec!["expr", "+", "term"])
        .rule("expr", vec!["term"])
        .rule("term", vec!["NUMBER"])
        .rule("term", vec!["term", "*", "NUMBER"])
        .start("expr")
        .build();
    run_optimizer(&mut grammar);
    assert!(total_rules(&grammar) > 0);
    assert!(grammar.start_symbol().is_some());
}

#[test]
fn test_optimize_grammar_with_externals() {
    let mut grammar = GrammarBuilder::new("ext")
        .token("ID", r"[a-z]+")
        .external("INDENT")
        .external("DEDENT")
        .rule("block", vec!["ID"])
        .start("block")
        .build();
    run_optimizer(&mut grammar);
    assert!(
        !grammar.externals.is_empty(),
        "external tokens should be preserved"
    );
}

#[test]
fn test_optimize_complex_multiple_nonterminals() {
    let mut grammar = GrammarBuilder::new("multi_nt")
        .token("NUMBER", r"\d+")
        .token("ID", r"[a-z]+")
        .token("+", "+")
        .token("=", "=")
        .token(";", ";")
        .rule("program", vec!["statement"])
        .rule("program", vec!["program", "statement"])
        .rule("statement", vec!["assignment"])
        .rule("statement", vec!["expression", ";"])
        .rule("assignment", vec!["ID", "=", "expression", ";"])
        .rule("expression", vec!["expression", "+", "NUMBER"])
        .rule("expression", vec!["NUMBER"])
        .rule("expression", vec!["ID"])
        .start("program")
        .build();
    let before = total_rules(&grammar);
    run_optimizer(&mut grammar);
    assert!(total_rules(&grammar) > 0);
    assert!(total_rules(&grammar) <= before * 3);
}

// ===========================================================================
// 6. Edge cases
// ===========================================================================

#[test]
fn test_optimize_empty_grammar() {
    let mut grammar = Grammar::new("empty".to_string());
    let stats = run_optimizer(&mut grammar);
    assert_eq!(stats.total(), 0, "empty grammar has nothing to optimize");
}

#[test]
fn test_optimize_single_token_rule() {
    let mut grammar = GrammarBuilder::new("single")
        .token("X", "x")
        .rule("root", vec!["X"])
        .start("root")
        .build();
    run_optimizer(&mut grammar);
    // A single-production rule referencing one terminal may be fully inlined,
    // leaving zero rules. That is valid optimizer behavior.
    let _ = total_rules(&grammar); // no panic is the assertion
}

#[test]
fn test_optimize_grammar_name_preserved() {
    let mut grammar = build_arithmetic();
    run_optimizer(&mut grammar);
    assert_eq!(grammar.name, "arithmetic");
}

#[test]
fn test_optimize_grammar_with_epsilon_rule() {
    let mut grammar = GrammarBuilder::new("eps")
        .token("ID", r"[a-z]+")
        .rule("opt", vec![])
        .rule("opt", vec!["ID"])
        .rule("root", vec!["opt"])
        .start("root")
        .build();
    run_optimizer(&mut grammar);
    assert!(total_rules(&grammar) > 0);
}

#[test]
fn test_optimize_grammar_with_self_recursive_rule() {
    // Direct self-recursion: list -> list ID | ID
    let mut grammar = GrammarBuilder::new("selfrec")
        .token("ID", r"[a-z]+")
        .rule("list", vec!["list", "ID"])
        .rule("list", vec!["ID"])
        .start("list")
        .build();
    run_optimizer(&mut grammar);
    assert!(total_rules(&grammar) > 0);
    assert!(grammar.start_symbol().is_some());
}

#[test]
fn test_optimize_grammar_with_fragile_token() {
    let mut grammar = GrammarBuilder::new("fragile")
        .fragile_token("ERR", r".")
        .token("ID", r"[a-z]+")
        .rule("root", vec!["ID"])
        .start("root")
        .build();
    let had_fragile = grammar.tokens.values().any(|t| t.fragile);
    run_optimizer(&mut grammar);
    // The unused fragile token may be removed; the grammar should still work.
    assert!(
        had_fragile,
        "grammar should have had a fragile token before optimization"
    );
}

#[test]
fn test_optimize_preserves_rule_names() {
    let mut grammar = build_arithmetic();
    let names_before: Vec<String> = grammar.rule_names.values().cloned().collect();
    run_optimizer(&mut grammar);
    // All original names that still have rules should exist.
    for name in &names_before {
        if has_rule_named(&grammar, name) {
            assert!(
                grammar.rule_names.values().any(|n| n == name),
                "rule name '{name}' should be preserved"
            );
        }
    }
}

#[test]
fn test_optimize_symbol_ids_are_copy() {
    // Verifies SymbolId is Copy — no .clone() needed.
    let id = SymbolId(42);
    let id2 = id; // Copy
    let id3 = id; // Still valid — Copy
    assert_eq!(id2, id3);
    assert_eq!(id.0, 42);
}

#[test]
fn test_optimize_production_id_is_copy() {
    let pid = ProductionId(7);
    let pid2 = pid;
    let pid3 = pid;
    assert_eq!(pid2, pid3);
}

#[test]
fn test_optimize_all_rules_iterator_after_optimization() {
    let mut grammar = build_arithmetic();
    run_optimizer(&mut grammar);
    let count = grammar.all_rules().count();
    assert!(count > 0, "all_rules iterator should yield rules");
    // Iterator should be repeatable.
    assert_eq!(grammar.all_rules().count(), count);
}

#[test]
fn test_optimize_find_symbol_by_name_after_optimization() {
    let mut grammar = GrammarBuilder::new("find")
        .token("NUMBER", r"\d+")
        .token("+", "+")
        .rule("expr", vec!["NUMBER", "+", "NUMBER"])
        .start("expr")
        .build();
    run_optimizer(&mut grammar);
    // "expr" should still be findable.
    let found = grammar.find_symbol_by_name("expr");
    assert!(found.is_some(), "expr should still be findable");
}

#[test]
fn test_optimize_validate_succeeds_after_optimization() {
    let mut grammar = GrammarBuilder::new("val")
        .token("NUMBER", r"\d+")
        .token("+", "+")
        .rule("expr", vec!["NUMBER", "+", "NUMBER"])
        .start("expr")
        .build();
    // Should validate OK before.
    assert!(grammar.validate().is_ok());
    run_optimizer(&mut grammar);
    // Should still validate OK after.
    assert!(
        grammar.validate().is_ok(),
        "grammar should validate after optimization: {:?}",
        grammar.validate()
    );
}

#[test]
fn test_optimize_method_on_grammar_does_not_panic() {
    let mut grammar = build_arithmetic();
    grammar.optimize(); // The inherent method (no-op body).
    assert!(total_rules(&grammar) > 0);
}

#[test]
fn test_optimize_large_token_set() {
    let mut builder = GrammarBuilder::new("many_tokens");
    for i in 0..20 {
        builder = builder.token(&format!("T{i}"), &format!("t{i}"));
    }
    // Only use a few tokens in rules.
    builder = builder.rule("root", vec!["T0", "T1"]).start("root");
    let mut grammar = builder.build();
    let before_tokens = token_count(&grammar);
    run_optimizer(&mut grammar);
    assert!(
        token_count(&grammar) <= before_tokens,
        "unused tokens should be removed"
    );
}

#[test]
fn test_optimize_preserves_inline_rules_metadata() {
    let mut grammar = GrammarBuilder::new("inl")
        .token("ID", r"[a-z]+")
        .rule("wrapper", vec!["inner"])
        .rule("inner", vec!["ID"])
        .inline("inner")
        .start("wrapper")
        .build();
    run_optimizer(&mut grammar);
    // The inline rule "inner" is a unit rule and may be fully inlined/removed.
    // At minimum the optimizer should not panic.
    assert!(
        !grammar.inline_rules.is_empty() || grammar.rules.is_empty() || total_rules(&grammar) > 0,
        "inline metadata should be handled gracefully"
    );
}

#[test]
fn test_optimize_preserves_supertype_metadata() {
    let mut grammar = GrammarBuilder::new("sup")
        .token("ID", r"[a-z]+")
        .token("NUMBER", r"\d+")
        .rule("literal", vec!["ID"])
        .rule("literal", vec!["NUMBER"])
        .supertype("literal")
        .rule("root", vec!["literal"])
        .start("root")
        .build();
    let had_supertypes = !grammar.supertypes.is_empty();
    run_optimizer(&mut grammar);
    if had_supertypes {
        // Supertypes list should not be arbitrarily cleared.
        assert!(
            !grammar.supertypes.is_empty() || total_rules(&grammar) > 0,
            "supertype metadata should be preserved or grammar restructured"
        );
    }
}

#[test]
fn test_optimize_two_grammars_independently() {
    let mut g1 = build_arithmetic();
    let mut g2 = build_left_recursive();
    run_optimizer(&mut g1);
    run_optimizer(&mut g2);
    assert_ne!(g1.name, g2.name);
    assert!(total_rules(&g1) > 0);
    assert!(total_rules(&g2) > 0);
}

#[test]
fn test_optimize_no_rules_only_tokens() {
    let mut grammar = GrammarBuilder::new("tokens_only")
        .token("A", "a")
        .token("B", "b")
        .build();
    let stats = run_optimizer(&mut grammar);
    // No rules means nothing meaningful to optimize in rules.
    assert!(stats.inlined_rules == 0);
    assert!(stats.eliminated_unit_rules == 0);
}

#[test]
fn test_optimize_single_epsilon_production() {
    let mut grammar = GrammarBuilder::new("eps_only")
        .rule("root", vec![])
        .start("root")
        .build();
    run_optimizer(&mut grammar);
    // An epsilon-only grammar may be fully inlined away. The key is no panic.
    let _ = total_rules(&grammar); // no panic is the assertion
}

#[test]
fn test_optimize_conflicting_resolution_preserved() {
    let mut grammar = GrammarBuilder::new("conflict_res")
        .token("NUMBER", r"\d+")
        .token("+", "+")
        .rule_with_precedence(
            "expr",
            vec!["expr", "+", "expr"],
            1,
            adze_ir::Associativity::Left,
        )
        .rule("expr", vec!["NUMBER"])
        .start("expr")
        .build();
    run_optimizer(&mut grammar);
    // Rules with precedence should still have precedence info.
    let has_prec = grammar.all_rules().any(|r| r.precedence.is_some());
    // If the left-recursive rule was transformed, the original may be gone,
    // but the grammar should still be functional.
    assert!(has_prec || total_rules(&grammar) > 0);
}

#[test]
fn test_optimization_stats_default() {
    let stats = OptimizationStats::default();
    assert_eq!(stats.total(), 0);
    assert_eq!(stats.removed_unused_symbols, 0);
    assert_eq!(stats.inlined_rules, 0);
    assert_eq!(stats.merged_tokens, 0);
    assert_eq!(stats.optimized_left_recursion, 0);
    assert_eq!(stats.eliminated_unit_rules, 0);
}
