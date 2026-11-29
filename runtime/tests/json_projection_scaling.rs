//! JSON projection must stay linear and stack-safe on deep selected trees.
//!
//! Regression coverage for the superlinear `to_json_value` blow-up: the
//! projection used to interpolate already-built child `Value`s through
//! `serde_json::json!`, which re-serializes (deep-clones) each subtree at
//! every ancestor, and it recursed one call frame per tree level.

#![cfg(all(test, feature = "pure-rust", feature = "serialization"))]

use adze::document::AdzeNode;
use serde_json::Value;

fn deep_source(terms: usize) -> String {
    let mut source = String::with_capacity(terms * 2);
    for index in 0..terms {
        if index > 0 {
            source.push('+');
        }
        source.push('1');
    }
    source
}

/// Iteratively check that a JSON node mirrors its document node exactly:
/// ids, kinds, ranges, points, flags, leaf text, and child edges in order.
fn assert_json_matches_document(root: AdzeNode<'_>, json_root: &Value) {
    let mut stack: Vec<(AdzeNode<'_>, &Value)> = vec![(root, json_root)];
    let mut visited = 0usize;
    while let Some((node, json)) = stack.pop() {
        visited += 1;
        assert_eq!(json["id"].as_u64(), Some(node.node_id().as_usize() as u64));
        assert_eq!(json["kind"].as_str(), node.kind_name());
        assert_eq!(json["kind_id"].as_u64(), Some(node.kind_id().0 as u64));
        assert_eq!(json["grammar_kind"].as_str(), node.grammar_name());
        assert_eq!(
            json["grammar_id"].as_u64(),
            Some(node.grammar_id().0 as u64)
        );
        assert_eq!(
            json["range"]["start_byte"].as_u64(),
            Some(node.start_byte() as u64)
        );
        assert_eq!(
            json["range"]["end_byte"].as_u64(),
            Some(node.end_byte() as u64)
        );
        let points = node.point_range();
        assert_eq!(
            json["range"]["start_point"]["row"].as_u64(),
            Some(u64::from(points.start.row))
        );
        assert_eq!(
            json["range"]["start_point"]["column"].as_u64(),
            Some(u64::from(points.start.column))
        );
        assert_eq!(
            json["range"]["end_point"]["row"].as_u64(),
            Some(u64::from(points.end.row))
        );
        assert_eq!(
            json["range"]["end_point"]["column"].as_u64(),
            Some(u64::from(points.end.column))
        );
        let flags = node.flags();
        assert_eq!(json["flags"]["named"].as_bool(), Some(flags.is_named()));
        assert_eq!(json["flags"]["visible"].as_bool(), Some(flags.is_visible()));
        assert_eq!(json["flags"]["extra"].as_bool(), Some(flags.is_extra()));
        assert_eq!(
            json["flags"]["terminal"].as_bool(),
            Some(flags.is_terminal())
        );
        assert_eq!(
            json["flags"]["supertype"].as_bool(),
            Some(flags.is_supertype())
        );
        assert_eq!(json["flags"]["error"].as_bool(), Some(flags.is_error()));
        assert_eq!(json["flags"]["missing"].as_bool(), Some(flags.is_missing()));
        assert_eq!(
            json["flags"]["has_error"].as_bool(),
            Some(flags.has_error())
        );
        if node.child_count() == 0 {
            assert_eq!(json["text"].as_str(), node.utf8_text().ok());
        } else {
            assert_eq!(json["text"], Value::Null);
        }
        let json_children = json["children"]
            .as_array()
            .expect("every JSON node carries a children array");
        assert_eq!(json_children.len(), node.child_count());
        // Push in reverse so traversal order does not matter; pairing is by
        // child_index position, which is asserted explicitly.
        for (child_index, json_edge) in json_children.iter().enumerate().rev() {
            let edge = node
                .child_edge(child_index)
                .expect("document edge for JSON child index");
            assert_eq!(json_edge["child_index"].as_u64(), Some(child_index as u64));
            assert_eq!(json_edge["field_name"].as_str(), edge.field_name());
            assert_eq!(
                json_edge["field_id"].as_u64(),
                edge.field_id().map(|field_id| u64::from(field_id.get()))
            );
            let child = edge.child().expect("document child for JSON edge");
            stack.push((child, &json_edge["node"]));
        }
    }
    assert_eq!(visited, root_document_node_count(root));
}

fn root_document_node_count(root: AdzeNode<'_>) -> usize {
    let mut stack = vec![root];
    let mut count = 0usize;
    while let Some(node) = stack.pop() {
        count += 1;
        for edge in node.child_edges() {
            if let Some(child) = edge.child() {
                stack.push(child);
            }
        }
    }
    count
}

#[test]
fn test_json_projection_deep_chain_matches_document_without_recursion() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;

    // A left-associative `1+1+...` chain nests one expression level per
    // term, so the selected tree is thousands of levels deep: recursive
    // projection overflowed the test-thread stack and subtree cloning made
    // even shallow versions take seconds before this fix.
    let source = deep_source(600);
    let document = grammar::parse_document(&source).expect("deep chain should parse");
    let json = document.to_json_value();
    assert_eq!(
        json["tree"]["root"]["range"]["end_byte"].as_u64(),
        Some(source.len() as u64)
    );
    assert_json_matches_document(document.tree().root(), &json["tree"]["root"]);
}

#[test]
fn test_json_projection_wide_source_matches_document() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;

    let document = grammar::parse_document("1+2*3-4/5").expect("wide source should parse");
    let json = document.to_json_value();
    assert_json_matches_document(document.tree().root(), &json["tree"]["root"]);
}
