//! `build_lr1_automaton_within` must keep a table that is small enough and
//! merge the states of one that is not.

use adze_glr_core::{
    FirstFollowSets, LexicalInterference, ParseTable, build_lr1_automaton,
    build_lr1_automaton_within,
};
use adze_ir::{Grammar, builder::GrammarBuilder};

/// The usual grammar that is LR(1) with states that differ only in lookahead:
/// `s = c c; c = "x" c | "y"`. It has ten canonical states and seven merged.
fn grammar() -> Grammar {
    GrammarBuilder::new("merging")
        .token("x", "x")
        .token("y", "y")
        .rule("s", vec!["c", "c"])
        .rule("c", vec!["x", "c"])
        .rule("c", vec!["y"])
        .start("s")
        .build()
}

fn actions(table: &ParseTable) -> usize {
    table.action_table.iter().flatten().map(Vec::len).sum()
}

#[test]
fn a_table_within_the_limit_is_the_canonical_table() {
    let grammar = grammar();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let canonical = build_lr1_automaton(&grammar, &sets).unwrap();
    let kept = build_lr1_automaton_within(&grammar, &sets, actions(&canonical), || {
        panic!("a table within the limit needs no lexical facts")
    })
    .unwrap();
    assert_eq!(kept.state_count, 10);
    assert_eq!(kept.action_table, canonical.action_table);
    assert_eq!(kept.goto_table, canonical.goto_table);
}

#[test]
fn a_larger_table_has_its_equivalent_states_merged() {
    let grammar = grammar();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let canonical = build_lr1_automaton(&grammar, &sets).unwrap();
    let merged = build_lr1_automaton_within(&grammar, &sets, actions(&canonical) - 1, || {
        LexicalInterference::default()
    })
    .unwrap();
    assert_eq!(merged.state_count, 7);
    assert_eq!(merged.action_table.len(), 7);
    assert_eq!(merged.goto_table.len(), 7);
}
