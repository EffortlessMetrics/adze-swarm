//! A rule that declares no level must not take one from an unrelated rule
//! that uses the same token.

use adze_glr_core::{Driver, FirstFollowSets, build_lr1_automaton};
use adze_ir::{Associativity, TokenPattern, builder::GrammarBuilder};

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

/// `s: x c p | y c q`, where `x` and `y` both read `a`.
#[test]
fn a_rule_without_a_level_ends_at_level_zero() {
    // The level says which rule to end with. An unrelated rule that uses `a`
    // at another level must not change that.
    for (level, unrelated, accepted) in [
        (2, None, "acp"),
        (2, Some(2), "acp"),
        (-1, Some(-1), "acq"),
        (0, Some(5), "acp acq"),
    ] {
        let mut grammar = GrammarBuilder::new("ending");
        for token in ["a", "c", "p", "q", "z"] {
            grammar = grammar.token(token, token);
        }
        grammar = grammar
            .rule("s", vec!["x", "c", "p"])
            .rule("s", vec!["y", "c", "q"])
            .rule_with_precedence("x", vec!["a"], level, Associativity::None)
            .rule("y", vec!["a"]);
        if let Some(level) = unrelated {
            grammar = grammar.rule_with_precedence("s", vec!["z", "a"], level, Associativity::None);
        }
        let grammar = grammar.start("s").build();
        let sets = FirstFollowSets::compute(&grammar).unwrap();
        let table = build_lr1_automaton(&grammar, &sets).unwrap();
        let symbol = |name: char| {
            let mut tokens = grammar.tokens.iter();
            let (id, _) = tokens
                .find(|(_, token)| token.name == name.to_string())
                .unwrap();
            u32::from(id.0)
        };
        for input in ["acp", "acq"] {
            let tokens = input
                .chars()
                .zip(0..)
                .map(|(c, at)| (symbol(c), at, at + 1));
            let parsed = Driver::new(&table).parse_tokens(tokens);
            assert_eq!(
                parsed.is_ok(),
                accepted.contains(input),
                "{level} {unrelated:?} {input}"
            );
        }
    }
}

/// `s: x sep y | a b z`, where `sep` is also skipped between tokens.
#[test]
fn a_ranked_rule_leaves_room_to_skip_an_extra() {
    let grammar = GrammarBuilder::new("skipped")
        .token("a", "a")
        .token("b", "b")
        .token("sep", ";")
        .token("y", "y")
        .token("z", "z")
        .extra("sep")
        .rule("s", vec!["x", "sep", "y"])
        .rule("s", vec!["a", "b", "z"])
        .rule_with_precedence("x", vec!["a", "b"], 2, Associativity::None)
        .start("s")
        .build();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &sets).unwrap();
    for input in ["abz", "ab;z", "ab;y", "a;b;y"] {
        let tokens = input.chars().zip(0..).map(|(c, at)| {
            let mut tokens = grammar.tokens.iter();
            let (id, _) = tokens
                .find(|(_, token)| {
                    matches!(&token.pattern, TokenPattern::String(text) if *text == c.to_string())
                })
                .unwrap();
            (u32::from(id.0), at, at + 1)
        });
        let parsed = Driver::new(&table).parse_tokens(tokens);
        assert!(parsed.is_ok(), "{input}");
    }
}
