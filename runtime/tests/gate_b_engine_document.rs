//! Gate B (B1+B3): deterministic and streaming owners must agree with
//! their documents, and a canonical flat `AdzeDocument` must clone/drop
//! without call-stack depth proportional to tree depth.
#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::document::ParseOutcome;

fn chain(terms: usize) -> String {
    let mut source = String::from("1");
    for _ in 1..terms {
        source.push_str("+1");
    }
    source
}

fn nested_if(depth: usize) -> String {
    let mut source = String::new();
    for _ in 0..depth {
        source.push_str("if a then ");
    }
    source.push_str("other");
    source
}

fn assert_flat_document_clone_drop(
    document: adze::document::AdzeDocument,
    min_nodes: usize,
    label: &str,
) {
    assert_eq!(document.outcome(), ParseOutcome::Complete, "{label}");
    assert!(document.diagnostics().is_empty(), "{label}");
    assert_eq!(document.metadata().error_count, 0, "{label}");
    let nodes = document.tree().node_count();
    let edges = document.tree().edge_count();
    assert!(nodes >= min_nodes, "{label}: nodes {nodes} < {min_nodes}");
    assert_eq!(edges + 1, nodes, "{label}: flat tree edges/nodes");

    let cloned = document.clone();
    assert_eq!(cloned.tree().node_count(), nodes, "{label} clone nodes");
    assert_eq!(cloned.tree().edge_count(), edges, "{label} clone edges");
    assert_eq!(
        cloned.source_text(),
        document.source_text(),
        "{label} clone source"
    );
    assert_eq!(
        cloned.outcome(),
        ParseOutcome::Complete,
        "{label} clone outcome"
    );
    // Explicit drops: a stack-proportional drop aborts the test process.
    drop(cloned);
    drop(document);
}

#[test]
fn gate_b_deterministic_document_deep_clone_drop() {
    // Left-associative deterministic tree: depth grows with term count.
    let document = adze_example::typed_ast_contract::grammar::parse_document(&chain(1_500))
        .expect("deterministic document");
    assert_flat_document_clone_drop(document, 1_500, "deterministic");
}

#[test]
fn gate_b_streaming_document_deep_clone_drop() {
    // Nested-if dangling-else routes through the streaming GLR owner
    // (verified in engine_convergence_dispatch for its table class);
    // its selected tree is a single deep chain, unlike the ambiguous
    // expression chain whose GLR stacks hit the active-stack limit.
    let document = adze_example::dangling_else::grammar::parse_document(&nested_if(1_500))
        .expect("streaming document");
    assert_flat_document_clone_drop(document, 1_500, "streaming");
}

#[test]
fn gate_b_parse_node_deep_clone_drop_is_iterative() {
    // The streaming owner's temporary recursive tree type: build a
    // single-child chain bottom-up, then clone and drop both copies.
    use adze::parser_v4::ParseNode;
    use adze_ir::SymbolId;
    let mut node = ParseNode {
        symbol: SymbolId(1),
        symbol_id: SymbolId(1),
        start_byte: 0,
        end_byte: 1,
        field_name: None,
        alias_symbol_id: None,
        children: Vec::new(),
    };
    for _ in 1..4_000 {
        node = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 1,
            field_name: Some("next".to_string()),
            alias_symbol_id: None,
            children: vec![node],
        };
    }
    let cloned = node.clone();
    let mut depth = 0usize;
    let mut cursor = &cloned;
    while let Some(child) = cursor.children.first() {
        depth += 1;
        cursor = child;
    }
    assert_eq!(depth, 3_999);
    drop(cloned);
    drop(node);
}

#[test]
fn gate_b_both_engines_agree_parse_document_on_failure() {
    // Deterministic owner.
    let errors = adze_example::typed_ast_contract::grammar::parse("1 +")
        .expect_err("deterministic truncated");
    let doc = adze_example::typed_ast_contract::grammar::parse_document("1 +").expect("doc");
    assert_ne!(doc.outcome(), ParseOutcome::Complete);
    assert_eq!(
        errors[0].start..errors[0].end,
        doc.diagnostics()[0].byte_span()
    );
    assert_eq!(errors[0].expected, doc.diagnostics()[0].expected);

    // Streaming owner.
    let errors =
        adze_example::ambiguous_expr::grammar::parse("1 +").expect_err("streaming truncated");
    let doc = adze_example::ambiguous_expr::grammar::parse_document("1 +").expect("doc");
    assert_ne!(doc.outcome(), ParseOutcome::Complete);
    assert!(!doc.diagnostics().is_empty());
    assert_eq!(
        errors[0].start..errors[0].end,
        doc.diagnostics()[0].byte_span()
    );
    assert_eq!(errors[0].expected, doc.diagnostics()[0].expected);
}
