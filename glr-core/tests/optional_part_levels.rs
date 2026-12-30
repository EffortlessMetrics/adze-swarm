//! A generated rule for an optional part has no level. Reducing it must not
//! hide the level of the rule that contains the part.

use adze_glr_core::{Action, Driver, FirstFollowSets, build_lr1_automaton};
use adze_ir::{Associativity, Grammar, SymbolId, builder::GrammarBuilder};

fn token(grammar: &Grammar, name: &str) -> SymbolId {
    let mut tokens = grammar.tokens.iter();
    *tokens.find(|(_, token)| token.name == name).unwrap().0
}

/// The left sides reduced before `lookahead`, one list for each state that
/// has completed `e: e or e`. A shift there counts as an empty name.
fn choices(grammar: &Grammar, lookahead: &str) -> Vec<Vec<String>> {
    let sets = FirstFollowSets::compute(grammar).unwrap();
    let table = build_lr1_automaton(grammar, &sets).unwrap();
    let reduced = |action: &Action| match action {
        Action::Reduce(rule) => {
            let rule = &table.rules[usize::from(rule.0)];
            Some((rule.lhs, rule.rhs_len))
        }
        _ => None,
    };
    let column = |name| table.symbol_to_index[&token(grammar, name)];
    let e = grammar.find_symbol_by_name("e").unwrap();
    table
        .action_table
        .iter()
        // Only a completed operator rule can reduce three symbols at `or`.
        .filter(|row| {
            row[column("or")]
                .iter()
                .filter_map(reduced)
                .any(|r| r == (e, 3))
        })
        .map(|row| {
            row[column(lookahead)]
                .iter()
                .map(|action| {
                    reduced(action).map_or_else(String::new, |(lhs, _)| {
                        grammar.rule_names.get(&lhs).cloned().unwrap_or_default()
                    })
                })
                .collect()
        })
        .collect()
}

/// `e: e or e [left 2] | e _not in e [level] | a` and `_not: "not" |`.
fn grammar(level: impl Into<Option<i16>>) -> Grammar {
    let mut grammar = GrammarBuilder::new("optional");
    for name in ["a", "or", "not", "in"] {
        grammar = grammar.token(name, name);
    }
    let not_in = vec!["e", "_not", "in", "e"];
    grammar = match level.into() {
        Some(level) => grammar.rule_with_precedence("e", not_in, level, Associativity::Left),
        None => grammar.rule("e", not_in),
    };
    grammar
        .rule_with_precedence("e", vec!["e", "or", "e"], 2, Associativity::Left)
        .rule("e", vec!["a"])
        .rule("_not", vec!["not"])
        .rule("_not", vec![])
        .start("e")
        .build()
}

#[test]
fn the_containing_rule_decides_before_an_absent_part() {
    // One such state completes `or`. The other completes `in`, where `or`
    // reduces too if `in` is stronger.
    let stronger = choices(&grammar(3), "in");
    assert!(stronger.contains(&vec!["_not".to_string()]), "{stronger:?}");
    let weaker = choices(&grammar(1), "in");
    assert!(!weaker.is_empty());
    assert!(weaker.iter().all(|cell| *cell == ["e"]), "{weaker:?}");
}

#[test]
fn a_present_part_is_decided_the_same_way() {
    let stronger = choices(&grammar(3), "not");
    assert!(stronger.contains(&vec![String::new()]), "{stronger:?}");
    let weaker = choices(&grammar(1), "not");
    assert!(weaker.iter().all(|cell| *cell == ["e"]), "{weaker:?}");
}

#[test]
fn a_part_of_a_rule_without_a_level_still_counts_as_level_zero() {
    let cells = choices(&grammar(None), "in");
    assert!(cells.iter().any(|cell| *cell == ["e"]), "{cells:?}");
}

/// `e: g t c [right 1] | g _part [right 2] | t e c [left 3] | x`, `t: c e` and
/// `_part: e |`. After `g`, a `c` can continue the first rule, or start a part
/// of the second one.
#[test]
fn a_weaker_rule_does_not_make_valid_input_unreadable() {
    let mut grammar = GrammarBuilder::new("disagree");
    for name in ["g", "c", "x"] {
        grammar = grammar.token(name, name);
    }
    let grammar = grammar
        .rule_with_precedence("e", vec!["g", "t", "c"], 1, Associativity::Right)
        .rule_with_precedence("e", vec!["g", "_part"], 2, Associativity::Right)
        .rule_with_precedence("e", vec!["t", "e", "c"], 3, Associativity::Left)
        .rule("e", vec!["x"])
        .rule("t", vec!["c", "e"])
        .rule("_part", vec!["e"])
        .rule("_part", vec![])
        .start("e")
        .build();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &sets).unwrap();
    for (input, valid) in [
        ("gcxc", true),
        ("gcgc", true),
        ("gcgcxcc", true),
        ("gc", false),
    ] {
        let tokens = input.chars().zip(0..).map(|(name, at)| {
            let id = token(&grammar, &name.to_string());
            (u32::from(id.0), at, at + 1)
        });
        let parsed = Driver::new(&table).parse_tokens(tokens);
        assert_eq!(parsed.is_ok(), valid, "{input}");
    }
}
