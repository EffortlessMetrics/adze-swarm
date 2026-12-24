//! Separate parsing from traversal of an already parsed subtree. The JSON
//! and S-expression cases use small fixture-specific encoders.

#[path = "support/arithmetic.rs"]
mod arithmetic;
#[path = "support/fixed.rs"]
mod fixed;

use adze::glr_tree_bridge::subtree_to_tree;
use adze::subtree::Subtree;
use criterion::{Criterion, criterion_group, criterion_main};
use std::{hint::black_box, sync::Arc};

const SMALL: &str = "1 + 2 * 3 + 4";

fn sum(count: usize) -> String {
    (1..=count)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(" + ")
}

fn serialize_subtree_json(subtree: &Subtree, source: &[u8]) -> serde_json::Value {
    let start = subtree.node.byte_range.start;
    let end = subtree.node.byte_range.end;
    let text = if subtree.children.is_empty() {
        Some(std::str::from_utf8(&source[start..end]).expect("UTF-8 leaf"))
    } else {
        None
    };
    let children: Vec<serde_json::Value> = subtree
        .children
        .iter()
        .map(|e| serialize_subtree_json(&e.subtree, source))
        .collect();
    serde_json::json!({
        "symbol": subtree.node.symbol_id.0,
        "start_byte": start,
        "end_byte": end,
        "is_error": subtree.node.is_error,
        "text": text,
        "children": children,
    })
}

// Recursive S-expression serialization of a Subtree

fn serialize_subtree_sexpr(subtree: &Subtree, source: &[u8]) -> String {
    let start = subtree.node.byte_range.start;
    let end = subtree.node.byte_range.end;
    if subtree.children.is_empty() {
        let text = std::str::from_utf8(&source[start..end]).expect("UTF-8 leaf");
        format!("\"{}\"", text.replace('"', "\\\""))
    } else {
        let children: Vec<String> = subtree
            .children
            .iter()
            .map(|e| serialize_subtree_sexpr(&e.subtree, source))
            .collect();
        format!(
            "(symbol_{} {})",
            subtree.node.symbol_id.0,
            children.join(" ")
        )
    }
}

// Depth-first visitor count over a Subtree

fn count_nodes(subtree: &Subtree) -> (usize, usize) {
    let mut nodes = 1usize;
    let mut leaves = if subtree.children.is_empty() {
        1usize
    } else {
        0
    };
    for edge in &subtree.children {
        let (n, l) = count_nodes(&edge.subtree);
        nodes += n;
        leaves += l;
    }
    (nodes, leaves)
}

fn parsing(c: &mut Criterion) {
    let fixture = fixed::Fixture::new(arithmetic::grammar());
    // Long inputs measure successful parses. Ambiguity stress belongs in
    // glr_parser_bench, where the number of alternatives is checked.
    for (name, input, terms) in [
        ("rt_parse_small_input", SMALL.to_owned(), 4),
        ("rt_parse_medium_input", sum(250), 250),
        ("rt_parse_large_input", sum(2500), 2500),
    ] {
        assert_eq!(fixture.tokens(&input).len(), 2 * terms - 1, "{name}");
        fixture.check(&input);
        c.bench_function(name, |b| b.iter(|| fixture.parse(black_box(&input))));
    }
}

fn traversal(c: &mut Criterion) {
    let fixture = fixed::Fixture::new(arithmetic::grammar());
    fixture.check(SMALL);
    let root = fixture.parse(SMALL);
    let source = SMALL.as_bytes();

    let json = serialize_subtree_json(&root, source);
    // Walk the source tree and the encoded value together, checking every
    // child in order. Use this walk as the independent node-count oracle.
    let mut stack = vec![(root.as_ref(), &json)];
    let mut nodes = 0;
    let mut leaves = Vec::new();
    while let Some((tree, value)) = stack.pop() {
        nodes += 1;
        let span = tree.node.byte_range.clone();
        assert_eq!(value["symbol"], tree.node.symbol_id.0);
        assert_eq!(value["start_byte"], span.start);
        assert_eq!(value["end_byte"], span.end);
        assert_eq!(value["is_error"], false);
        let children = value["children"].as_array().expect("encoded children");
        assert_eq!(children.len(), tree.children.len());
        if children.is_empty() {
            let text = value["text"].as_str().expect("encoded leaf text");
            assert_eq!(text, &SMALL[span]);
            leaves.push(text);
        } else {
            assert_eq!(value.get("text"), Some(&serde_json::Value::Null));
            stack.extend(
                tree.children
                    .iter()
                    .zip(children)
                    .rev()
                    .map(|(edge, child)| (edge.subtree.as_ref(), child)),
            );
        }
    }
    assert_eq!(leaves, ["1", "+", "2", "*", "3", "+", "4"]);
    assert_eq!(count_nodes(&root), (nodes, leaves.len()));
    let sexpr = serialize_subtree_sexpr(&root, source);
    let terminals = sexpr.split('"').skip(1).step_by(2).collect::<Vec<_>>();
    assert_eq!(terminals, leaves);
    assert_eq!(sexpr.matches("(symbol_").count(), nodes - leaves.len());
    let build = |root: &Arc<Subtree>| {
        subtree_to_tree(Arc::clone(root), source.to_vec(), fixture.grammar.clone())
    };
    let tree = build(&root);
    assert!(!tree.root_node().has_error());
    assert_eq!(tree.root_node().end_byte(), source.len());

    c.bench_function("rt_serialize_json", |b| {
        b.iter(|| serialize_subtree_json(black_box(&root), source))
    });
    c.bench_function("rt_serialize_sexpr", |b| {
        b.iter(|| serialize_subtree_sexpr(black_box(&root), source))
    });
    c.bench_function("rt_visitor_traversal", |b| {
        b.iter(|| count_nodes(black_box(&root)))
    });
    c.bench_function("rt_tree_construction", |b| {
        b.iter(|| build(black_box(&root)))
    });
}

criterion_group!(benches, parsing, traversal);
criterion_main!(benches);
