//! Ambiguity stress cases for the legacy fixed-token GLR adapter.

#[path = "support/fixed.rs"]
mod fixed;

use adze_ir::builder::GrammarBuilder;
use criterion::{Criterion, criterion_group, criterion_main};
use std::{collections::BTreeSet, hint::black_box};

fn forks(c: &mut Criterion) {
    let grammar = GrammarBuilder::new("ambiguous")
        .token("NUMBER", r"/[0-9]+/")
        .token("+", "+")
        .token("*", "*")
        .token("(", "(")
        .token(")", ")")
        .rule("expression", vec!["expression", "+", "expression"])
        .rule("expression", vec!["expression", "*", "expression"])
        .rule("expression", vec!["(", "expression", ")"])
        .rule("expression", vec!["NUMBER"])
        .start("expression")
        .build();
    let fixture = fixed::Fixture::new(grammar);
    // Short inputs have exactly known complete parses. The fixed-token
    // parser compresses large sets of stacks, so check branching before EOF
    // on the longer inputs without assuming exhaustive enumeration.
    for (name, input, operators, min_peak, complete) in [
        ("parse_simple_expression", "1 + 2 * 3", "+*", 2, Some(2)),
        (
            "parse_deeply_nested",
            "((((1 + 2) * 3) + 4) * 5)",
            "+*+*",
            1,
            Some(1),
        ),
        (
            "parse_five_alternatives",
            "1 + 2 + 3 + 4",
            "+++",
            5,
            Some(5),
        ),
        (
            "parse_highly_ambiguous",
            "1 + 2 + 3 + 4 + 5 + 6 + 7 + 8",
            "+++++++",
            5,
            None,
        ),
        (
            "parse_mixed_forks",
            "1 * 2 + 3 * 4 + 5 * 6",
            "*+*+*",
            5,
            None,
        ),
    ] {
        fixture.check(input);
        let mut parser = fixture.parser();
        let mut peak = 0;
        let tokens = fixture.tokens(input);
        let observed: String = tokens
            .iter()
            .map(|t| t.text.as_str())
            .filter(|t| matches!(*t, "+" | "*"))
            .collect();
        assert_eq!(observed, operators, "{name}");
        let terms = tokens
            .iter()
            .filter(|t| t.text.parse::<u32>().is_ok())
            .count();
        assert_eq!(terms, operators.len() + 1, "{name}");
        for token in &tokens {
            parser.process_token(token.symbol_id, &token.text, token.byte_offset);
            peak = peak.max(parser.stack_count());
        }
        assert!(peak >= min_peak, "{name} reached only {peak} stacks");
        parser.process_eof(input.len());
        let alternatives = parser
            .finish_all_alternatives()
            .expect("complete GLR parse");
        // Equal leaves can still belong to different trees. Record the
        // ordered child counts to distinguish the groupings of each input.
        let mut shapes = BTreeSet::new();
        for root in &alternatives {
            fixed::check_tree(root, &tokens, input.len());
            let mut shape = Vec::new();
            let mut todo = vec![root.as_ref()];
            while let Some(node) = todo.pop() {
                shape.push(node.children.len());
                todo.extend(node.children.iter().rev().map(|edge| edge.subtree.as_ref()));
            }
            assert!(shapes.insert(shape), "duplicate grouping in {name}");
        }
        if let Some(expected) = complete {
            assert_eq!(alternatives.len(), expected, "{name}");
        } else {
            assert!(!alternatives.is_empty(), "{name}");
        }
        c.bench_function(name, |b| b.iter(|| fixture.parse(black_box(input))));
    }
}

criterion_group!(benches, forks);
criterion_main!(benches);
