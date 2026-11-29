//! Probe fixed-bridge vs streaming ambiguity summaries for ambiguous_expr (#892).

#![cfg(all(feature = "pure-rust", feature = "glr", feature = "runtime-e2e"))]

use adze::__private::{align_true_glr_parse_table_to_language_symbols, lex_with_language_fn};
use adze::decoder::{decode_grammar, decode_parse_table};
use adze::glr_parser::GLRParser;
use adze::glr_streaming_runtime::parse_with_streaming_driver;
use adze_example::ambiguous_expr::grammar;

#[test]
fn ambiguous_expr_fixed_bridge_exposes_ambiguity_summary() {
    let language = grammar::language();
    let source = "1 + 2 + 3";
    let bytes = source.as_bytes();
    let mut parse_table = decode_parse_table(language);
    align_true_glr_parse_table_to_language_symbols(language, &mut parse_table);
    let grammar_ir = parse_table.grammar.clone();
    let mut parser = GLRParser::new(parse_table, grammar_ir);

    let lex_fn = language.lex_fn.expect("lex_fn");
    for token in lex_with_language_fn(language, lex_fn, bytes).expect("lex") {
        parser.process_token(token.symbol_id, &token.text, token.byte_offset);
    }
    parser.process_eof(bytes.len());
    let summary = parser
        .finish_ambiguity_summary()
        .expect("ambiguity summary should not error");
    assert!(
        summary.is_some(),
        "fixed bridge should retain ambiguity summary for {source:?}, got {summary:?}"
    );
}

/// Structural identity of one retained subtree: symbol, byte range, error
/// flag and, in child order, each edge's field id followed by the child tree.
fn subtree_signature(node: &adze::subtree::Subtree) -> String {
    let mut signature = format!(
        "({} {}..{} err={} [",
        node.node.symbol_id.0,
        node.node.byte_range.start,
        node.node.byte_range.end,
        node.node.is_error
    );
    for edge in &node.children {
        signature.push_str(&format!("f{}:", edge.field_id));
        signature.push_str(&subtree_signature(&edge.subtree));
    }
    signature.push_str("])");
    signature
}

fn preorder_child_counts(node: &adze::subtree::Subtree) -> Vec<usize> {
    let mut counts = vec![node.children.len()];
    for edge in &node.children {
        counts.extend(preorder_child_counts(&edge.subtree));
    }
    counts
}

/// The two dangling-else alternatives share every serialized summary field
/// (same root, span, precedence, cost and node count), so summary/index
/// assertions alone cannot tell them apart. They are distinct only in tree
/// structure: the selected alternative attaches `else` to the inner `if`
/// (inner statement spans the full tail with six children), the other
/// attaches it to the outer `if` (inner statement ends before `else`).
#[test]
fn dangling_else_alternatives_are_structurally_distinct_and_selected_is_nearest_else() {
    use adze_example::dangling_else::grammar;

    let language = grammar::language();
    let source = "if a then if b then other else other";
    let bytes = source.as_bytes();
    let mut parse_table = decode_parse_table(language);
    align_true_glr_parse_table_to_language_symbols(language, &mut parse_table);
    let grammar_ir = parse_table.grammar.clone();
    let mut parser = GLRParser::new(parse_table, grammar_ir);

    let lex_fn = language.lex_fn.expect("lex_fn");
    for token in lex_with_language_fn(language, lex_fn, bytes).expect("lex") {
        parser.process_token(token.symbol_id, &token.text, token.byte_offset);
    }
    parser.process_eof(bytes.len());

    let summary = parser
        .finish_ambiguity_summary()
        .expect("ambiguity summary should not error")
        .expect("dangling-else should retain two complete alternatives");
    assert_eq!(summary.span, 0..source.len());
    assert_eq!(summary.alternatives.len(), 2);
    for (position, alternative) in summary.alternatives.iter().enumerate() {
        assert_eq!(alternative.index, position);
        assert_eq!(alternative.span, 0..source.len());
        assert_eq!(alternative.dynamic_precedence, 0);
        assert!(!alternative.in_error);
        assert_eq!(alternative.cost, 0);
        assert_eq!(alternative.node_count, 15);
    }
    assert_eq!(
        summary.alternatives[0].root_symbol, summary.alternatives[1].root_symbol,
        "both alternatives share the Statement root symbol"
    );

    // The generated document route must report the identical summary, so its
    // `selected` index addresses the same canonical alternative proved below.
    let document = grammar::parse_document(source).expect("parse_document should succeed");
    assert_eq!(document.ambiguities(), std::slice::from_ref(&summary));

    let alternatives = parser
        .finish_all_alternatives()
        .expect("retained alternative trees should be available");
    assert_eq!(alternatives.len(), summary.alternatives.len());
    let signatures: Vec<String> = alternatives
        .iter()
        .map(|tree| subtree_signature(tree))
        .collect();
    assert_ne!(
        signatures[0], signatures[1],
        "alternatives with identical summary fields must still differ structurally"
    );

    let selected_index = summary
        .selected
        .expect("a selected alternative is recorded");
    let selected = &alternatives[selected_index];
    let unselected = &alternatives[1 - selected_index];
    // Nearest-else (selected): outer statement has four children and its
    // inner statement spans `10..36` with six children including `else`.
    assert_eq!(
        preorder_child_counts(selected),
        vec![4, 0, 1, 0, 0, 6, 0, 1, 0, 0, 1, 0, 0, 1, 0]
    );
    assert_eq!(selected.children[3].subtree.node.byte_range, 10..36);
    assert_eq!(selected.children[3].subtree.children.len(), 6);
    // Outer-else (unselected): outer statement has six children and its
    // inner statement stops at `10..25` with four children.
    assert_eq!(
        preorder_child_counts(unselected),
        vec![6, 0, 1, 0, 0, 4, 0, 1, 0, 0, 1, 0, 0, 1, 0]
    );
    assert_eq!(unselected.children[3].subtree.node.byte_range, 10..25);
    assert_eq!(unselected.children[3].subtree.children.len(), 4);

    // The selected index must identify the tree `finish` actually returns.
    let finished = parser.finish().expect("selected tree should finish");
    assert_eq!(subtree_signature(&finished), signatures[selected_index]);
}

#[test]
fn ambiguous_expr_streaming_exposes_ambiguity_summary() {
    let language = grammar::language();
    let source = "1 + 2 + 3";
    let parse_table = decode_parse_table(language);
    let grammar_ir = decode_grammar(language);
    let parsed = parse_with_streaming_driver(source, language, parse_table, &grammar_ir)
        .expect("streaming parse should succeed");
    assert!(
        parsed.ambiguities.is_some(),
        "streaming forest should expose native ambiguity summaries for {source:?}: {:?}",
        parsed.ambiguities
    );

    let document = grammar::parse_document(source).expect("parse_document should succeed");
    assert!(
        !document.ambiguities().is_empty(),
        "parse_document should expose ambiguity summaries for {source:?}: {:?}",
        document.ambiguities()
    );
}
