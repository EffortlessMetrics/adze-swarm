//! Accounting for retained ambiguity, with an allowance small enough to reach.

use super::*;
use crate::{FirstFollowSets, build_lr1_automaton};
use adze_ir::builder::GrammarBuilder;

/// Parse one-byte tokens and return what the driver reports about its limits.
fn parse(
    builder: GrammarBuilder,
    input: &str,
    allowance: usize,
) -> (Result<Forest, GlrError>, Option<(usize, usize)>) {
    let mut grammar = builder.start("S").build();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let tokens = input.char_indices().map(|(at, letter)| {
        let symbol = grammar.find_symbol_by_name(&letter.to_string()).unwrap();
        (u32::from(symbol.0), at as u32, at as u32 + 1)
    });
    let mut driver = Driver::new(&table);
    driver.shared_link_limit = allowance;
    let result = driver.parse_tokens(tokens);
    (result, driver.active_stack_limit_failure())
}

#[test]
fn a_long_deterministic_unwind_uses_no_allowance() {
    // Two empty symbols in a row stack one new parser state on another.
    for rule in [vec!["z", "S"], vec!["z", "A", "B", "S"]] {
        let builder = GrammarBuilder::new("right_recursive")
            .token("z", "z")
            .rule("S", rule)
            .rule("S", vec![])
            .rule("A", vec![])
            .rule("B", vec![]);
        let (result, limit) = parse(builder, &"z".repeat(500), 0);
        let forest = result.expect("one parse needs no allowance");
        assert_eq!(limit, None);
        assert_eq!(forest.view().span(forest.view().roots()[0]).end, 500);
    }
}

#[test]
fn equal_rules_on_one_path_use_the_allowance() {
    let builder = || {
        GrammarBuilder::new("equal_rules")
            .token("a", "a")
            .rule("S", vec!["S", "A"])
            .rule("S", vec!["A"])
            .rule("A", vec!["a"])
            .rule("A", vec!["a"])
            .rule("A", vec!["a"])
    };
    // Every token retains two derivations beyond the first.
    assert!(parse(builder(), "aaaa", 8).0.is_ok());
    let (result, limit) = parse(builder(), "aaaaa", 8);
    assert!(result.is_err());
    assert_eq!(limit, Some((5, 8)));
}

#[test]
fn rules_on_one_lookahead_share_the_allowance() {
    let builder = |copies: usize| {
        let mut builder = GrammarBuilder::new("shared_allowance")
            .token("x", "x")
            .token("e", "e")
            .rule("A", vec!["x"])
            .rule("A", vec!["x", "x"]);
        for _ in 0..copies {
            builder = builder.rule("S", vec!["A", "A", "A", "A", "e"]);
        }
        builder
    };
    // Six x tokens split into four parts of one or two in six ways. The
    // links before `e` are the same however many equal rules follow it.
    let least = |copies| {
        (0..200)
            .find(|&allowance| parse(builder(copies), "xxxxxxe", allowance).0.is_ok())
            .expect("a small allowance is enough")
    };
    assert_eq!(least(3) - least(1), 12);
}

#[test]
fn abandoned_repairs_return_their_allowance() {
    let mut grammar = GrammarBuilder::new("abandoned_repairs")
        .token("a", "a")
        .token("x", "x")
        .token("y", "y")
        .token("q", "q")
        .rule("S", vec!["E", "x", "y"])
        .rule("S", vec!["q"])
        .rule("E", vec!["E", "E"])
        .rule("E", vec!["a"])
        .start("S")
        .build();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let parses = |skipped: usize, allowance: usize| {
        let input = format!("aaaa{}xy", "q".repeat(skipped));
        let lex = |input: &str, pos: usize, _: crate::LexMode| {
            let letter = input.get(pos..pos + 1)?;
            Some(crate::ts_lexer::NextToken {
                kind: u32::from(grammar.find_symbol_by_name(letter)?.0),
                start: pos as u32,
                end: pos as u32 + 1,
            })
        };
        let mut driver = Driver::new(&table);
        driver.shared_link_limit = allowance;
        let result = driver.parse_streaming(&input, lex, None::<fn(&str, usize, &[bool], _) -> _>);
        result.is_ok()
    };
    // Each q makes the driver try to insert x, which reduces the ambiguous
    // prefix again. No insertion lets it use the q, so it skips the q.
    let least = (0..500).find(|&allowance| parses(1, allowance));
    let least = least.expect("a small allowance is enough");
    assert!(least > 0);
    assert!(
        parses(40, least),
        "40 abandoned repairs need more than {least}"
    );
}
