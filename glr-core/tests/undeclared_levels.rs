//! A rule that declares no level must not take one from an unrelated rule
//! that uses the same token.

use adze_glr_core::{Driver, FirstFollowSets, build_lr1_automaton};
use adze_ir::{Associativity, builder::GrammarBuilder};

/// `e: a e e [left 0] | e e [2] | a a`, where only `a a` has no level.
#[test]
fn a_rule_without_a_level_keeps_valid_input() {
    let grammar = GrammarBuilder::new("undeclared")
        .token("a", "a")
        .rule_with_precedence("e", vec!["a", "e", "e"], 0, Associativity::Left)
        .rule_with_precedence("e", vec!["e", "e"], 2, Associativity::None)
        .rule("e", vec!["a", "a"])
        .start("e")
        .build();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &sets).unwrap();
    let (&token, _) = grammar.tokens.first().unwrap();
    for length in 1..=7u32 {
        let tokens = (0..length).map(|at| (u32::from(token.0), at, at + 1));
        // Two pairs join, and a leading `a` can start the longer rule.
        let valid = !matches!(length, 1 | 3);
        let parsed = Driver::new(&table).parse_tokens(tokens);
        assert_eq!(parsed.is_ok(), valid, "{length} tokens");
    }
}
