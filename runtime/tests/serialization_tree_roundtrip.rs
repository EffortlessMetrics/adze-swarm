//! Pure-Rust tree serializer roundtrips on generated precedence/GLR trees.
//!
//! Witness: `TreeSerializer` used to emit `symbol_<id>` / `field_<id>`
//! placeholders for pure-Rust trees, discarding the kind and field names
//! that `ParsedNode::kind()` / `ParsedNode::field_name()` resolve and that
//! the Tree-sitter serializer variants emit. These tests serialize real
//! parsed trees, roundtrip the JSON through `SerializedNode`, and compare
//! every node against the native tree facts.

#![cfg(all(feature = "pure-rust", feature = "serialization"))]

use adze::pure_incremental::Tree;
use adze::pure_parser::{ParsedNode, Parser};
use adze::serialization::{
    CompactSerializer, SExpr, SExpressionSerializer, SerializedNode, TreeSerializer, parse_sexpr,
};

fn assert_serialized_matches(node: &ParsedNode, serialized: &SerializedNode, source: &[u8]) {
    assert_eq!(
        serialized.kind,
        node.kind(),
        "serialized kind should be the resolved node kind, not a placeholder"
    );
    assert!(
        !serialized.kind.starts_with("symbol_"),
        "serialized kind must not be a symbol_<id> placeholder: {}",
        serialized.kind
    );
    let expected_field = match node.field_name() {
        Some(name) => Some(name.to_string()),
        None => node.field_id.map(|id| format!("field_{id}")),
    };
    assert_eq!(serialized.field_name, expected_field);
    assert_eq!(serialized.is_named, node.is_named);
    assert_eq!(serialized.is_error, node.is_error);
    assert_eq!(serialized.is_missing, node.is_missing);
    assert_eq!(serialized.start_byte, node.start_byte);
    assert_eq!(serialized.end_byte, node.end_byte);
    assert_eq!(
        serialized.start_position,
        (
            node.start_point.row as usize,
            node.start_point.column as usize
        )
    );
    assert_eq!(
        serialized.end_position,
        (node.end_point.row as usize, node.end_point.column as usize)
    );
    if node.children.is_empty() {
        let expected_text = String::from_utf8_lossy(&source[node.start_byte..node.end_byte]);
        assert_eq!(serialized.text.as_deref(), Some(expected_text.as_ref()));
    } else {
        assert_eq!(serialized.text, None);
    }
    assert_eq!(serialized.children.len(), node.children.len());
    for (child, serialized_child) in node.children.iter().zip(&serialized.children) {
        assert_serialized_matches(child, serialized_child, source);
    }
}

fn collect_list_heads(expr: &SExpr, out: &mut Vec<String>) {
    if let SExpr::List(items) = expr {
        if let Some(SExpr::Atom(head)) = items.first() {
            out.push(head.clone());
        }
        for item in items {
            collect_list_heads(item, out);
        }
    }
}

fn collect_internal_kinds(node: &ParsedNode, out: &mut Vec<String>) {
    if !node.children.is_empty() {
        out.push(node.kind().to_string());
        for child in &node.children {
            collect_internal_kinds(child, out);
        }
    }
}

fn check_precedence_tree(source: &str) {
    let mut parser = Parser::new();
    parser
        .set_language(&adze_example::arithmetic::generated::LANGUAGE)
        .expect("generated arithmetic language should load");
    let result = parser.parse_string(source);
    assert!(
        result.errors.is_empty(),
        "precedence fixture {source:?} should parse cleanly: {:?}",
        result.errors.len()
    );
    let root = result
        .root
        .expect("precedence fixture should produce a root");

    // TreeSerializer -> JSON -> SerializedNode must preserve native facts.
    let serializer = TreeSerializer::new(source.as_bytes()).with_max_text_length(None);
    let serialized = serializer
        .serialize_node(&root)
        .expect("fixture is shallow");
    assert_serialized_matches(&root, &serialized, source.as_bytes());
    let json = serde_json::to_string(&serialized).expect("SerializedNode should encode as JSON");
    let restored: SerializedNode =
        serde_json::from_str(&json).expect("SerializedNode JSON should roundtrip");
    assert_serialized_matches(&root, &restored, source.as_bytes());
    assert_eq!(
        serde_json::to_string(&restored).expect("restored node should re-encode"),
        json,
        "SerializedNode JSON roundtrip should be byte-stable for {source:?}"
    );

    // S-expression output must carry resolved kinds and remain parseable.
    let tree = Tree::new(
        root,
        &adze_example::arithmetic::generated::LANGUAGE,
        source.as_bytes(),
    );
    let sexpr = SExpressionSerializer::new(source.as_bytes()).serialize_tree(&tree);
    assert!(
        !sexpr.contains("symbol_") && !sexpr.contains("field_"),
        "sexpr should not contain placeholder names: {sexpr}"
    );
    let parsed = parse_sexpr(&sexpr).expect("serialized sexpr should parse");
    let mut heads = Vec::new();
    collect_list_heads(&parsed, &mut heads);
    let mut expected_kinds = Vec::new();
    collect_internal_kinds(tree.root_node(), &mut expected_kinds);
    // Field labels appear as extra `name:` head atoms; compare kind heads in order.
    let kind_heads: Vec<_> = heads
        .into_iter()
        .filter(|head| !head.ends_with(':'))
        .collect();
    assert_eq!(
        kind_heads, expected_kinds,
        "sexpr list heads should match native internal kinds for {source:?}: {sexpr}"
    );

    // Compact JSON must carry the same resolved kinds.
    let compact_json = CompactSerializer::new(source.as_bytes())
        .serialize_tree(&tree)
        .expect("compact serialization should succeed");
    for kind in &expected_kinds {
        assert!(
            compact_json.contains(&format!("\"t\":\"{kind}\"")),
            "compact JSON should contain resolved kind {kind}: {compact_json}"
        );
    }
    assert!(
        !compact_json.contains("symbol_") && !compact_json.contains("field_"),
        "compact JSON should not contain placeholder names: {compact_json}"
    );
}

#[test]
fn tree_serializers_preserve_precedence_tree_facts() {
    check_precedence_tree("1-2*3");
    check_precedence_tree("1*2-3");
    check_precedence_tree("42");
}

#[test]
fn tree_serializers_preserve_ambiguous_glr_tree_facts() {
    let source = "1 + 2 + 3";
    let mut parser = Parser::new();
    parser
        .set_language(&adze_example::ambiguous_expr::generated::LANGUAGE)
        .expect("generated ambiguous language should load");
    let result = parser.parse_string(source);
    let Some(root) = result.root else {
        // The pure LR driver may refuse the ambiguous grammar; the GLR
        // document path owns that fixture. Nothing to serialize here.
        return;
    };
    let serializer = TreeSerializer::new(source.as_bytes()).with_max_text_length(None);
    let serialized = serializer
        .serialize_node(&root)
        .expect("fixture is shallow");
    assert_serialized_matches(&root, &serialized, source.as_bytes());
    let json = serde_json::to_string(&serialized).expect("SerializedNode should encode as JSON");
    let restored: SerializedNode =
        serde_json::from_str(&json).expect("SerializedNode JSON should roundtrip");
    assert_serialized_matches(&root, &restored, source.as_bytes());
}
