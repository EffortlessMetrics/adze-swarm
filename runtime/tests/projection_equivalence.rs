//! Projection equivalence canaries for the GLR toolkit productization lane.
//!
//! These tests keep the API-foundation rule concrete: `AdzeDocument` is the
//! parse truth, and typed AST, typed CST, JSON, diagnostics, and Tree-sitter
//! compatibility should agree with document facts instead of constructing
//! separate parse-shaped products.

#![cfg(all(
    test,
    feature = "pure-rust",
    feature = "ts-compat",
    feature = "serialization"
))]

use adze::{
    adze_ir::RuleId,
    document::{ADZE_DOCUMENT_JSON_SCHEMA, AdzeNode, SyntaxNode},
    parser_v4::Parser as CoreParser,
    ts_compat::{Language, Node as TsNode, Tree},
};
use serde_json::Value;
use std::sync::Arc;

#[test]
fn generated_document_ast_cst_and_json_projections_agree() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar::{self, Expr};

    let source = "1+2*3";
    let parsed = grammar::parse(source).expect("typed AST parse should succeed");
    let document = grammar::parse_document(source)
        .expect("parse_document should return the canonical AdzeDocument");

    let document_ast: Expr = document
        .ast()
        .expect("document-backed typed AST projection should succeed");
    assert_eq!(
        document_ast, parsed,
        "parse() and parse_document().ast() should select the same typed AST"
    );

    let syntax_root = grammar::syntax::source_file(&document)
        .expect("generated typed CST root should cast from the document root");
    let root = document.tree().root();
    assert_eq!(syntax_root.node_id(), root.node_id());
    assert_eq!(syntax_root.text(), Some(source));
    assert_eq!(syntax_root.kind_name(), root.kind_name());

    let add_node =
        find_node(root, "Expr_Add", source).expect("generic CST should contain the add node");
    let add = grammar::syntax::ExprAdd::cast(&document, add_node.node_id())
        .expect("typed CST add wrapper should cast from the same document node");
    assert_same_node(add, add_node);

    let left = add.left().expect("typed CST should expose left field");
    let operator = add
        .operator()
        .expect("typed CST should expose operator field");
    let right = add.right().expect("typed CST should expose right field");
    let generic_left = add_node
        .edge_by_field_name("left")
        .and_then(|edge| edge.child())
        .expect("generic document should expose left field edge");
    let generic_operator = add_node
        .edge_by_field_name("operator")
        .and_then(|edge| edge.child())
        .expect("generic document should expose operator field edge");
    let generic_right = add_node
        .edge_by_field_name("right")
        .and_then(|edge| edge.child())
        .expect("generic document should expose right field edge");
    assert_same_node(left, generic_left);
    assert_same_node(operator, generic_operator);
    assert_same_node(right, generic_right);
    assert_eq!(left.text(), Some("1"));
    assert_eq!(operator.text(), Some("+"));
    assert_eq!(right.text(), Some("2*3"));

    let json = document.to_json_value();
    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    assert_eq!(
        json["diagnostics"].as_array().map(Vec::len),
        Some(document.diagnostics().len())
    );
    assert_json_node_matches_document(root, &json["tree"]["root"]);
}

#[test]
fn tree_sitter_projection_matches_document_selected_tree() {
    let lang = fielded_arithmetic_language();
    let mut parser = CoreParser::new(lang.grammar.clone(), lang.table.clone(), lang.name.clone());

    let source = "1-2";
    let document = parser
        .parse_document(source)
        .expect("core parser should return an AdzeDocument");
    let ts_tree = Tree::from_document(Arc::clone(&lang), &document);

    assert_eq!(ts_tree.error_count(), document.metadata().error_count);
    assert_ts_node_matches_document(
        document.tree().root(),
        ts_tree.root_node(),
        source.as_bytes(),
    );
    assert_eq!(
        ts_tree.root_node().to_sexp(),
        "(source_file (expression left: (expression (number)) right: (expression (number))))",
        "Tree-sitter S-expression should be a selected-tree projection over document edges"
    );
}

#[test]
fn diagnostic_document_and_json_projection_agree_for_recovered_input() {
    use adze_example::typed_ast_contract::grammar;

    let source = "1 +";
    let document = grammar::parse_document(source)
        .expect("parse_document should preserve partial facts for bad input");
    let parse_errors = grammar::parse(source).expect_err("strict typed parse should reject input");
    let json = document.to_json_value();

    assert!(document.tree().has_errors());
    assert!(!document.diagnostics().is_empty());
    assert_eq!(
        json["tree"]["root"]["flags"]["has_error"].as_bool(),
        Some(true)
    );
    assert_eq!(
        json["diagnostics"].as_array().map(Vec::len),
        Some(document.diagnostics().len())
    );

    for (error, diagnostic) in parse_errors.iter().zip(document.diagnostics()) {
        assert_eq!(error.byte_span(), diagnostic.byte_span());
        assert_eq!(error.expected, diagnostic.expected);
    }

    let json_diagnostic = json["diagnostics"]
        .as_array()
        .and_then(|diagnostics| diagnostics.first())
        .expect("diagnostic JSON should serialize the native diagnostic");
    let native_diagnostic = document
        .diagnostics()
        .first()
        .expect("recovered document should contain a diagnostic");
    assert_eq!(
        json_diagnostic["start_byte"].as_u64(),
        Some(native_diagnostic.byte_span().start as u64)
    );
    assert_eq!(
        json_diagnostic["end_byte"].as_u64(),
        Some(native_diagnostic.byte_span().end as u64)
    );
    assert_eq!(
        json_diagnostic["expected"].as_array().map(Vec::len),
        Some(native_diagnostic.expected.len())
    );
}

fn fielded_arithmetic_language() -> Arc<Language> {
    let mut lang = (*adze_example::ts_langs::arithmetic()).clone();
    lang.table.field_names = vec![
        "left".to_string(),
        "operator".to_string(),
        "right".to_string(),
    ];
    lang.table.field_map.insert((RuleId(2), 0), 0);
    lang.table.field_map.insert((RuleId(2), 1), 1);
    lang.table.field_map.insert((RuleId(2), 2), 2);
    Arc::new(lang)
}

fn assert_same_node<'doc>(wrapper: impl SyntaxNode<'doc>, node: AdzeNode<'doc>) {
    assert_eq!(wrapper.node_id(), node.node_id());
    assert_eq!(wrapper.kind_name(), node.kind_name());
    assert_eq!(wrapper.byte_range(), Some(node.byte_range()));
    assert_eq!(wrapper.point_range(), Some(node.point_range()));
    assert_eq!(wrapper.text(), node.utf8_text().ok());
}

fn assert_json_node_matches_document(node: AdzeNode<'_>, json: &Value) {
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
        Some(node.byte_range().start as u64)
    );
    assert_eq!(
        json["range"]["end_byte"].as_u64(),
        Some(node.byte_range().end as u64)
    );
    assert_eq!(
        json["range"]["start_point"]["row"].as_u64(),
        Some(node.point_range().start.row as u64)
    );
    assert_eq!(
        json["range"]["start_point"]["column"].as_u64(),
        Some(node.point_range().start.column as u64)
    );
    assert_eq!(
        json["range"]["end_point"]["row"].as_u64(),
        Some(node.point_range().end.row as u64)
    );
    assert_eq!(
        json["range"]["end_point"]["column"].as_u64(),
        Some(node.point_range().end.column as u64)
    );
    assert_eq!(json["flags"]["named"].as_bool(), Some(node.is_named()));
    assert_eq!(json["flags"]["extra"].as_bool(), Some(node.is_extra()));
    assert_eq!(json["flags"]["error"].as_bool(), Some(node.is_error()));
    assert_eq!(json["flags"]["missing"].as_bool(), Some(node.is_missing()));
    assert_eq!(json["flags"]["has_error"].as_bool(), Some(node.has_error()));

    let json_children = json["children"]
        .as_array()
        .expect("document JSON nodes should serialize child edges");
    assert_eq!(json_children.len(), node.child_count());
    for (child_index, json_edge) in json_children.iter().enumerate() {
        let edge = node
            .child_edge(child_index)
            .expect("native document edge should resolve");
        assert_eq!(json_edge["child_index"].as_u64(), Some(child_index as u64));
        assert_eq!(json_edge["field_name"].as_str(), edge.field_name());
        assert_eq!(
            json_edge["field_id"].as_u64(),
            edge.field_id().map(|field_id| field_id.get() as u64)
        );
        assert_json_node_matches_document(
            edge.child().expect("native edge child should resolve"),
            &json_edge["node"],
        );
    }
}

fn assert_ts_node_matches_document(
    document_node: AdzeNode<'_>,
    ts_node: TsNode<'_>,
    source: &[u8],
) {
    assert_eq!(ts_node.kind(), document_node.kind_name().unwrap_or(""));
    assert_eq!(
        ts_node.grammar_name(),
        document_node.grammar_name().unwrap_or("")
    );
    assert_eq!(ts_node.kind_id(), document_node.kind_id().0);
    assert_eq!(ts_node.grammar_id(), document_node.grammar_id().0);
    assert_eq!(ts_node.byte_range(), document_node.byte_range());
    assert_eq!(
        ts_node
            .utf8_text(source)
            .expect("projection text should be UTF-8"),
        document_node
            .utf8_text()
            .expect("document text should be UTF-8")
    );
    assert_eq!(
        ts_node.start_position().row,
        document_node.point_range().start.row
    );
    assert_eq!(
        ts_node.start_position().column,
        document_node.point_range().start.column
    );
    assert_eq!(
        ts_node.end_position().row,
        document_node.point_range().end.row
    );
    assert_eq!(
        ts_node.end_position().column,
        document_node.point_range().end.column
    );
    assert_eq!(ts_node.is_named(), document_node.is_named());
    assert_eq!(ts_node.is_extra(), document_node.is_extra());
    assert_eq!(ts_node.is_error(), document_node.is_error());
    assert_eq!(ts_node.is_missing(), document_node.is_missing());
    assert_eq!(ts_node.has_error(), document_node.has_error());
    assert_eq!(ts_node.child_count(), document_node.child_count());
    assert_eq!(
        ts_node.named_child_count(),
        (0..document_node.child_count())
            .filter_map(|index| document_node.child(index))
            .filter(AdzeNode::is_named)
            .count()
    );

    for child_index in 0..document_node.child_count() {
        assert_eq!(
            ts_node.field_name_for_child(child_index),
            document_node.field_name_for_child(child_index)
        );
        assert_eq!(
            ts_node
                .field_id_for_child(child_index)
                .map(|field_id| field_id.get()),
            document_node
                .field_id_for_child(child_index)
                .map(|field_id| field_id.get())
        );
        let document_child = document_node
            .child(child_index)
            .expect("document child should resolve");
        let ts_child = ts_node
            .child(child_index)
            .expect("Tree-sitter projection child should resolve");
        assert_ts_node_matches_document(document_child, ts_child, source);
    }
}

fn find_node<'doc>(node: AdzeNode<'doc>, kind: &str, text: &str) -> Option<AdzeNode<'doc>> {
    if node.kind_name() == Some(kind) && node.utf8_text().ok() == Some(text) {
        return Some(node);
    }

    for child_index in 0..node.child_count() {
        let child = node.child(child_index)?;
        if let Some(found) = find_node(child, kind, text) {
            return Some(found);
        }
    }

    None
}

// ─── GLR conflict-fixture projection equivalence (#892 / #870) ───────────────

#[cfg(feature = "glr")]
#[test]
fn glr_ambiguous_expr_parse_document_ast_and_json_agree() {
    use adze_example::ambiguous_expr::grammar::{self, Expr};

    let source = "1 + 2 + 3";
    let selected = grammar::parse(source).expect("GLR parse should select a typed AST");
    let document = grammar::parse_document(source)
        .expect("GLR parse_document should return the canonical document");
    let document_ast: Expr = document
        .ast()
        .expect("document-backed AST should agree with parse()");
    assert_eq!(document_ast, selected);

    assert!(
        !document.ambiguities().is_empty(),
        "ambiguous_expr should expose ambiguity summaries for {source:?}"
    );

    let json = document.to_json_value();
    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    let json_ambiguities = json["ambiguities"]
        .as_array()
        .expect("document JSON should serialize ambiguity summaries");
    assert_eq!(
        json_ambiguities.len(),
        document.ambiguities().len(),
        "JSON ambiguity summaries should match native document facts"
    );
    assert_json_node_matches_document(document.tree().root(), &json["tree"]["root"]);
}

#[cfg(feature = "glr")]
#[test]
fn glr_reduce_reduce_document_ambiguity_matches_json() {
    use adze_example::reduce_reduce::grammar;

    let source = "x";
    let document = grammar::parse_document(source).expect("reduce_reduce parse_document");
    assert!(
        !document.ambiguities().is_empty(),
        "reduce_reduce should expose reduce/reduce ambiguity summaries"
    );

    let json = document.to_json_value();
    let json_ambiguities = json["ambiguities"]
        .as_array()
        .expect("reduce/reduce ambiguity should serialize to JSON");
    assert_eq!(json_ambiguities.len(), document.ambiguities().len());
    assert_json_node_matches_document(document.tree().root(), &json["tree"]["root"]);
}

#[cfg(feature = "glr")]
#[test]
fn glr_precedence_control_parse_document_ast_agree_without_ambiguity() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar::{self, Expr};

    let source = "1+2*3";
    let selected = grammar::parse(source).expect("precedence-resolved parse should succeed");
    let document = grammar::parse_document(source).expect("parse_document should succeed");
    let document_ast: Expr = document
        .ast()
        .expect("document AST projection should succeed");
    assert_eq!(document_ast, selected);
    assert!(
        document.ambiguities().is_empty(),
        "precedence-resolved control should not claim ambiguity summaries"
    );

    let json = document.to_json_value();
    assert!(
        json["ambiguities"].as_array().is_some_and(Vec::is_empty),
        "precedence control JSON should not serialize ambiguity summaries"
    );
}

#[cfg(feature = "glr")]
#[test]
fn glr_ambiguous_expr_recovered_input_diagnostic_json_agrees() {
    use adze_example::ambiguous_expr::grammar;

    let source = "1 + @";
    let document =
        grammar::parse_document(source).expect("bad input should return a recovered document");
    let json = document.to_json_value();

    assert!(document.tree().has_errors());
    assert!(!document.diagnostics().is_empty());
    assert_eq!(
        json["diagnostics"].as_array().map(Vec::len),
        Some(document.diagnostics().len())
    );
    assert!(
        document.ambiguities().is_empty(),
        "error documents should not claim ambiguity summaries"
    );
    assert!(
        json["ambiguities"].as_array().is_some_and(Vec::is_empty),
        "error document JSON should not serialize ambiguity summaries"
    );
}

/// GLR generated grammars may not yet preserve every Tree-sitter metadata bit
/// (e.g. `is_named`) through decode-only `Language` tables; prove the selected-tree
/// subset: kind, span, text, and error facts agree.
#[cfg(feature = "glr")]
fn assert_glr_ts_compat_selected_tree_matches_document(
    document: &adze::document::AdzeDocument,
    ts_tree: &Tree,
    source: &str,
) {
    let doc_root = document.tree().root();
    let ts_root = ts_tree.root_node();
    let bytes = source.as_bytes();

    assert_eq!(ts_root.kind(), doc_root.kind_name().unwrap_or(""));
    assert_eq!(ts_root.start_byte(), doc_root.byte_range().start);
    assert_eq!(ts_root.end_byte(), doc_root.byte_range().end);
    assert_eq!(
        ts_root
            .utf8_text(bytes)
            .expect("ts-compat text should be UTF-8"),
        doc_root.utf8_text().expect("document text should be UTF-8")
    );
    assert_eq!(ts_tree.error_count(), document.metadata().error_count);
    assert_eq!(ts_root.has_error(), doc_root.has_error());
    assert!(
        !ts_root.to_sexp().contains("MISSING"),
        "GLR ts-compat projection should not produce a MISSING root for {source:?}: {}",
        ts_root.to_sexp()
    );
}

// ─── GLR supported-matrix extension (#892 / #857) ────────────────────────────
//
// Completes projection-equivalence coverage for the two supported streaming-route
// grammars in `glr_supported_streaming_route` not covered by the core canaries.

#[cfg(feature = "glr")]
#[test]
fn glr_dangling_else_parse_document_ast_and_json_agree() {
    use adze_example::dangling_else::grammar::{self, Statement};

    let source = "if a then if b then other else other";
    let selected = grammar::parse(source).expect("dangling-else GLR parse should succeed");
    let document = grammar::parse_document(source)
        .expect("dangling-else parse_document should return the canonical document");
    let document_ast: Statement = document
        .ast()
        .expect("document-backed AST should agree with parse()");
    assert_eq!(document_ast, selected);
    assert!(
        document.diagnostics().is_empty(),
        "dangling-else clean input should not emit diagnostics"
    );
    assert!(
        !document.ambiguities().is_empty(),
        "dangling-else should expose shift/reduce ambiguity summaries for {source:?}"
    );

    let json = document.to_json_value();
    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    let json_ambiguities = json["ambiguities"]
        .as_array()
        .expect("dangling-else JSON should serialize ambiguity summaries");
    assert_eq!(
        json_ambiguities.len(),
        document.ambiguities().len(),
        "JSON ambiguity summaries should match native document facts"
    );
    assert_json_node_matches_document(document.tree().root(), &json["tree"]["root"]);
    assert_dangling_else_ambiguity_json_matches_native(&document, &json);

    // Clean-after-failure: a truncated input produces an error document,
    // and parsing the clean source afterwards reproduces the same facts.
    let failed = grammar::parse_document("if a then if b then other else")
        .expect("truncated dangling-else should return a recovered document");
    assert!(failed.tree().has_errors());
    assert!(!failed.diagnostics().is_empty());
    let reparsed =
        grammar::parse_document(source).expect("clean re-parse after failure should succeed");
    let reparsed_ast: Statement = reparsed
        .ast()
        .expect("re-parsed document AST should agree with parse()");
    assert_eq!(reparsed_ast, selected);
    assert_eq!(reparsed.ambiguities(), document.ambiguities());
    assert_eq!(reparsed.to_json_value(), json);
}

/// Complete alternative identity for the dangling-else ambiguity: every
/// serialized alternative field must equal the native summary, and the
/// native facts themselves are pinned to independently expected values.
/// The two alternatives share root, span, precedence, cost and node count,
/// so they are distinguished structurally (nearest- versus outer-else) in
/// `glr_ambiguity_parity_probe`; here `selected` must be the canonical
/// index of that nearest-else alternative, not merely an in-range index.
fn assert_dangling_else_ambiguity_json_matches_native(
    document: &adze::document::AdzeDocument,
    json: &Value,
) {
    assert_eq!(document.ambiguities().len(), 1);
    let ambiguity = &document.ambiguities()[0];
    assert_eq!(ambiguity.span, 0..36);
    assert_eq!(
        format!("{:?}", ambiguity.selection_reason),
        "StableStructuralTieBreak"
    );
    assert_eq!(ambiguity.selected, Some(0));
    assert_eq!(ambiguity.alternatives.len(), 2);

    // `root_symbol` is the GLR table symbol of the alternative root, a
    // different identity domain from the document node's grammar id; for
    // this generated grammar both alternatives root at symbol 13.
    for (position, alternative) in ambiguity.alternatives.iter().enumerate() {
        assert_eq!(alternative.index, position);
        assert_eq!(alternative.root_symbol.0, 13);
        assert_eq!(alternative.span, 0..36);
        assert_eq!(alternative.dynamic_precedence, 0);
        assert!(!alternative.in_error);
        assert_eq!(alternative.cost, 0);
        assert_eq!(alternative.node_count, 15);
    }

    let json_ambiguity = &json["ambiguities"][0];
    assert_eq!(json_ambiguity["span"]["start_byte"].as_u64(), Some(0));
    assert_eq!(json_ambiguity["span"]["end_byte"].as_u64(), Some(36));
    assert_eq!(
        json_ambiguity["selection_reason"].as_str(),
        Some("StableStructuralTieBreak")
    );
    assert_eq!(json_ambiguity["selected"].as_u64(), Some(0));
    let json_alternatives = json_ambiguity["alternatives"]
        .as_array()
        .expect("ambiguity JSON should serialize alternatives");
    assert_eq!(json_alternatives.len(), ambiguity.alternatives.len());
    for (native, projected) in ambiguity.alternatives.iter().zip(json_alternatives) {
        assert_eq!(projected["index"].as_u64(), Some(native.index as u64));
        assert_eq!(
            projected["root_symbol"].as_u64(),
            Some(u64::from(native.root_symbol.0))
        );
        assert_eq!(
            projected["span"]["start_byte"].as_u64(),
            Some(native.span.start as u64)
        );
        assert_eq!(
            projected["span"]["end_byte"].as_u64(),
            Some(native.span.end as u64)
        );
        assert_eq!(
            projected["dynamic_precedence"].as_i64(),
            Some(i64::from(native.dynamic_precedence))
        );
        assert_eq!(projected["in_error"].as_bool(), Some(native.in_error));
        assert_eq!(projected["cost"].as_u64(), Some(native.cost as u64));
        assert_eq!(
            projected["node_count"].as_u64(),
            Some(native.node_count as u64)
        );
    }
}

/// Recursive selected-tree subset for generated GLR grammars: kind, grammar
/// name, byte/point ranges, text, error/missing/has-error flags, child
/// order and field names must agree at every node. (`is_named` is excluded:
/// generated tables do not preserve that bit through the ts-compat adapter,
/// as noted on `assert_glr_ts_compat_selected_tree_matches_document`.)
fn assert_ts_node_matches_document_recursive(
    document_node: AdzeNode<'_>,
    ts_node: TsNode<'_>,
    source: &[u8],
) {
    assert_eq!(ts_node.kind(), document_node.kind_name().unwrap_or(""));
    assert_eq!(
        ts_node.grammar_name(),
        document_node.grammar_name().unwrap_or("")
    );
    assert_eq!(ts_node.byte_range(), document_node.byte_range());
    assert_eq!(
        ts_node.start_position().row,
        document_node.point_range().start.row
    );
    assert_eq!(
        ts_node.start_position().column,
        document_node.point_range().start.column
    );
    assert_eq!(
        ts_node.end_position().row,
        document_node.point_range().end.row
    );
    assert_eq!(
        ts_node.end_position().column,
        document_node.point_range().end.column
    );
    assert_eq!(
        ts_node
            .utf8_text(source)
            .expect("ts-compat text should be UTF-8"),
        document_node
            .utf8_text()
            .expect("document text should be UTF-8")
    );
    assert_eq!(ts_node.is_error(), document_node.is_error());
    assert_eq!(ts_node.is_missing(), document_node.is_missing());
    assert_eq!(ts_node.has_error(), document_node.has_error());
    assert_eq!(ts_node.child_count(), document_node.child_count());
    for child_index in 0..document_node.child_count() {
        assert_eq!(
            ts_node.field_name_for_child(child_index),
            document_node.field_name_for_child(child_index)
        );
        let document_child = document_node
            .child(child_index)
            .expect("document child should resolve");
        let ts_child = ts_node
            .child(child_index)
            .expect("ts-compat child should resolve");
        assert_ts_node_matches_document_recursive(document_child, ts_child, source);
    }
}

#[cfg(feature = "glr")]
#[test]
fn glr_dangling_else_tree_sitter_projection_matches_document_recursively() {
    use adze_example::dangling_else::grammar;

    let lang = Arc::new(Language::from_ts_language(
        "dangling_else",
        grammar::language(),
    ));
    let source = "if a then if b then other else other";
    let document = grammar::parse_document(source)
        .expect("dangling-else parse_document should return the canonical document");
    let ts_tree = Tree::from_document(Arc::clone(&lang), &document);

    assert_glr_ts_compat_selected_tree_matches_document(&document, &ts_tree, source);
    assert_ts_node_matches_document_recursive(
        document.tree().root(),
        ts_tree.root_node(),
        source.as_bytes(),
    );
    // to_sexp renders named nodes only (the established ts-compat
    // convention); anonymous keywords and leaves are proved node-by-node
    // by the recursive match above, not by this string.
    assert_eq!(
        ts_tree.root_node().to_sexp(),
        "(source_file (Statement (Expr (/[a-z]+/)) (Statement (Expr (/[a-z]+/)) (Statement) (Statement))))",
        "ts-compat should project the nearest-else selected tree recursively"
    );
    assert_dangling_else_ambiguity_json_matches_native(&document, &document.to_json_value());
}

const DANGLING_ELSE_CHILD_ENV: &str = "ADZE_1031_DANGLING_ELSE_CHILD";

fn dangling_else_projection_digest() -> String {
    use adze_example::dangling_else::grammar::{self, Statement};

    let source = "if a then if b then other else other";
    let document = grammar::parse_document(source).expect("dangling-else document");
    let ast: Statement = document.ast().expect("dangling-else AST");
    let lang = Arc::new(Language::from_ts_language(
        "dangling_else",
        grammar::language(),
    ));
    let ts_tree = Tree::from_document(lang, &document);
    format!(
        "ast={ast:?}|json={}|sexp={}",
        serde_json::to_string(&document.to_json_value()).expect("document JSON"),
        ts_tree.root_node().to_sexp()
    )
}

#[cfg(feature = "glr")]
#[test]
fn glr_dangling_else_projection_digest_child() {
    let digest = dangling_else_projection_digest();
    println!("DANGLING_ELSE_DIGEST={digest}");
    assert!(
        digest.contains("IfThenElse"),
        "digest should record the nearest-else AST: {digest}"
    );
}

#[cfg(feature = "glr")]
#[test]
fn glr_dangling_else_separate_processes_agree_on_projection() {
    if std::env::var_os(DANGLING_ELSE_CHILD_ENV).is_some() {
        return;
    }
    let expected = dangling_else_projection_digest();
    let exe = std::env::current_exe().expect("test binary path should be available");
    for run in 0..2 {
        let output = std::process::Command::new(&exe)
            .args([
                "glr_dangling_else_projection_digest_child",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(DANGLING_ELSE_CHILD_ENV, "1")
            .output()
            .expect("separate-process child should launch");
        assert!(
            output.status.success(),
            "separate-process child {run} should pass: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).expect("child stdout should be UTF-8");
        // The harness may prefix the child's println with its own test line,
        // so locate the marker as a substring and take the rest of that line.
        let digest_start = stdout
            .find("DANGLING_ELSE_DIGEST=")
            .unwrap_or_else(|| panic!("child {run} should print a digest, got: {stdout}"))
            + "DANGLING_ELSE_DIGEST=".len();
        let digest = stdout[digest_start..]
            .lines()
            .next()
            .expect("digest line should be present")
            .trim();
        assert_eq!(
            digest, expected,
            "separate process {run} should produce the identical dangling-else projection"
        );
    }
}

#[cfg(feature = "glr")]
#[test]
fn glr_streaming_lex_modes_parse_document_ast_and_json_agree() {
    use adze_example::streaming_lex_modes::grammar::{self, Document};

    let source = "1+2\n";
    let selected = grammar::parse(source).expect("streaming_lex_modes GLR parse should succeed");
    let document = grammar::parse_document(source)
        .expect("streaming_lex_modes parse_document should return the canonical document");
    let document_ast: Document = document
        .ast()
        .expect("document-backed AST should agree with parse()");
    assert_eq!(document_ast, selected);
    assert!(
        document.diagnostics().is_empty(),
        "streaming_lex_modes clean input should not emit diagnostics"
    );
    assert!(
        document.tree().root().byte_range().end >= source.len(),
        "meaningful newline byte should survive streaming lexing in document span"
    );

    let json = document.to_json_value();
    assert_eq!(json["schema"].as_str(), Some(ADZE_DOCUMENT_JSON_SCHEMA));
    assert_json_node_matches_document(document.tree().root(), &json["tree"]["root"]);
}

/// #898/#870: real generated streaming-GLR EOF recovery must agree across
/// native outcome/diagnostics, JSON, ts-compat, and the typed-AST guard.
/// Independently expected facts for `Expr -> Expr "+" Expr | Number` on
/// `"7 +"`: `parse()` fails at EOF expecting `number`; the document is
/// Recovered (not Complete/Failed), carries one diagnostic at 3..3, and
/// extraction rejects before any counted converter runs.
#[cfg(feature = "glr")]
#[test]
fn glr_streaming_recovered_eof_projections_agree() {
    use adze_example::native_failure_facts_1030::NATIVE_FAILURE_FACTS_1030_CALLS;
    use adze_example::native_failure_facts_1030::grammar::{self, Expr};
    use std::sync::atomic::Ordering;

    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap();
    NATIVE_FAILURE_FACTS_1030_CALLS.store(0, Ordering::SeqCst);

    let source = "7 +";
    let parse_errors = grammar::parse(source).expect_err("truncated streaming input must fail");
    assert_eq!(parse_errors.len(), 1);
    assert_eq!(parse_errors[0].byte_span(), 3..3);
    assert_eq!(parse_errors[0].expected, vec!["number".to_string()]);

    let document = grammar::parse_document(source).expect("document keeps recovery facts");
    assert_eq!(document.outcome(), adze::document::ParseOutcome::Recovered);
    assert_eq!(document.metadata().error_count, 1);
    assert!(document.tree().has_errors());
    assert!(document.tree().root().has_error());
    assert_eq!(document.diagnostics().len(), 1);
    let diagnostic = &document.diagnostics()[0];
    assert_eq!(diagnostic.byte_span(), 3..3);
    assert_eq!(diagnostic.expected, vec!["number".to_string()]);
    assert_eq!(
        diagnostic.byte_span(),
        parse_errors[0].byte_span(),
        "document and parse() must agree on the EOF failure span"
    );
    // A missing/error node at EOF is the native recovery fact behind the outcome.
    let mut missing_at_eof = false;
    for index in 0..document.tree().node_count() {
        let node = document
            .tree()
            .node(adze::document::NodeId::new(index))
            .expect("node id from node_count must resolve");
        if node.is_missing() && node.byte_range() == (3..3) {
            missing_at_eof = true;
            assert!(
                node.is_error(),
                "missing EOF node must also be error: {node:?}"
            );
        }
    }
    assert!(
        missing_at_eof,
        "recovered tree must retain a missing node at EOF"
    );

    let ast_errors = document
        .ast::<Expr>()
        .expect_err("recovered document must reject typed extraction");
    assert_eq!(ast_errors[0].byte_span(), parse_errors[0].byte_span());
    assert_eq!(
        NATIVE_FAILURE_FACTS_1030_CALLS.load(Ordering::SeqCst),
        0,
        "recovered extraction must reject before any converter runs"
    );

    let json = document.to_json_value();
    assert_eq!(json["metadata"]["outcome"].as_str(), Some("recovered"));
    assert_eq!(json["metadata"]["error_count"].as_u64(), Some(1));
    assert_json_node_matches_document(document.tree().root(), &json["tree"]["root"]);
    assert!(
        json["ambiguities"].as_array().is_some_and(Vec::is_empty),
        "recovered EOF document must not claim ambiguities"
    );

    let lang = Arc::new(Language::from_ts_language(
        "native_failure_facts_1030",
        grammar::language(),
    ));
    let ts_tree = Tree::from_document(Arc::clone(&lang), &document);
    assert_ts_node_matches_document(
        document.tree().root(),
        ts_tree.root_node(),
        source.as_bytes(),
    );
}

#[cfg(feature = "glr")]
#[test]
fn glr_ambiguous_expr_tree_sitter_projection_matches_document() {
    use adze_example::ambiguous_expr::grammar;

    let lang = Arc::new(Language::from_ts_language(
        "ambiguous_expr",
        grammar::language(),
    ));
    let source = "1 + 2 + 3";
    let document = grammar::parse_document(source)
        .expect("GLR parse_document should return the canonical document");
    let ts_tree = Tree::from_document(Arc::clone(&lang), &document);

    assert_glr_ts_compat_selected_tree_matches_document(&document, &ts_tree, source);
    assert!(
        !document.ambiguities().is_empty(),
        "ambiguous_expr should retain ambiguity summaries alongside ts-compat projection"
    );
}

#[cfg(feature = "glr")]
#[test]
fn glr_ambiguous_expr_parser_parse_aligns_with_parse_document() {
    use adze::ts_compat::Parser as TsParser;
    use adze_example::ambiguous_expr::grammar;

    let lang = Arc::new(Language::from_ts_language(
        "ambiguous_expr",
        grammar::language(),
    ));
    let source = "1 + 2 * 3";
    let document = grammar::parse_document(source).expect("parse_document should succeed");

    let mut ts_parser = TsParser::new();
    ts_parser
        .set_language(Arc::clone(&lang))
        .expect("set_language should succeed");
    let ts_tree = ts_parser
        .parse(source, None)
        .expect("Parser::parse should succeed on generated GLR language");

    assert_glr_ts_compat_selected_tree_matches_document(&document, &ts_tree, source);
}

#[cfg(feature = "glr")]
#[test]
fn glr_reduce_reduce_tree_sitter_projection_matches_document() {
    use adze_example::reduce_reduce::grammar;

    let lang = Arc::new(Language::from_ts_language(
        "reduce_reduce",
        grammar::language(),
    ));
    let source = "x";
    let document = grammar::parse_document(source)
        .expect("reduce_reduce parse_document should return the canonical document");
    let ts_tree = Tree::from_document(Arc::clone(&lang), &document);

    assert_glr_ts_compat_selected_tree_matches_document(&document, &ts_tree, source);
    assert!(
        !document.ambiguities().is_empty(),
        "reduce_reduce should retain ambiguity summaries alongside ts-compat projection"
    );
}
