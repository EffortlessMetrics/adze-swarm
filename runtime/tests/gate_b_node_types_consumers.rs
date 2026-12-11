//! Gate B consumer equivalence oracle.
//!
//! One source is read through three public surfaces — generated typed
//! `parse`, generated `parse_document`, and the document query matcher —
//! and the node-types `children` facts consumed by the document must
//! agree with the emitted node-types JSON for the same language.
//! Stacking note: the `children`/`subtypes` emission this consumes is
//! also carried by PR #1302 (`swarm/next-compiler-13`); when this branch
//! is stacked on that PR, keep its producer hunk and retain only the
//! document/query consumers here.

#![cfg(all(test, feature = "pure-rust", feature = "ts-compat", feature = "query"))]

use adze::parser_v4::Parser as CoreParser;
use adze::query::matcher_v2::QueryMatcher;
use adze_example::fielded_precedence_typed_cst_contract::grammar::{self, Expr};
use std::sync::Arc;

#[test]
fn parse_parse_document_and_query_agree_on_one_source() {
    let source = "1+2*3";
    let typed = grammar::parse(source).expect("typed parse");
    let document = grammar::parse_document(source).expect("document parse");

    // parse == parse_document: the document's typed projection is the
    // same value the typed front door returns.
    let from_document: Expr = document.ast().expect("document typed AST");
    assert_eq!(typed, from_document);
    assert!(matches!(typed, Expr::Add { .. }));

    // parse_document == query: the query matcher over the document
    // captures exactly the two operand expressions of the Add node.
    let mut query_grammar = adze_ir::Grammar::new("gate-b-oracle".to_string());
    for symbol in document.language().symbols() {
        query_grammar
            .rule_names
            .insert(symbol.symbol_id(), symbol.name().to_string());
        query_grammar.rules.entry(symbol.symbol_id()).or_default();
    }
    let query = adze::query::compile_query("(Expr_Add (Expr @side) (Expr @side))", &query_grammar)
        .expect("query compiles over document language facts");
    let matcher = QueryMatcher::new(&query, source, &[]);
    let matches = matcher.matches_document(&document);
    assert_eq!(matches.len(), 1);
    let texts: Vec<&str> = matches[0]
        .captures
        .iter()
        .map(|capture| {
            let node = document
                .tree()
                .node(capture.node_id)
                .expect("captured id resolves");
            &source[node.byte_range()]
        })
        .collect();
    assert_eq!(texts, vec!["1", "2*3"]);
    assert_eq!(document.validate_fields(), Ok(()));
}

#[test]
fn document_children_consumption_agrees_with_node_types_json() {
    let lang = Arc::new((*adze_example::ts_langs::arithmetic()).clone());
    let mut parser = CoreParser::new(lang.grammar.clone(), lang.table.clone(), lang.name.clone());
    let document = parser
        .parse_document("1-2")
        .expect("document parse should succeed");

    // Document side: source_file admits expression as its only child.
    let language = document.language();
    let source_file = language
        .symbols()
        .iter()
        .find(|symbol| symbol.name() == "source_file")
        .expect("source_file kind")
        .symbol_id();
    let children = language
        .child_semantics(source_file)
        .expect("source_file must carry child facts");
    let document_child_names: Vec<&str> = children
        .target_kinds
        .iter()
        .map(|id| language.symbol_name(*id).expect("child kind name"))
        .collect();
    assert_eq!(document_child_names, vec!["expression"]);

    // Node-types side: the same facts in the emitted JSON.
    let entries: Vec<serde_json::Value> =
        serde_json::from_str(&lang.node_types_json()).expect("valid node-types JSON");
    let source_file_entry = entries
        .iter()
        .find(|entry| entry["type"] == "source_file")
        .expect("node-types must contain source_file");
    let json_child_names: Vec<&str> = source_file_entry["children"]["types"]
        .as_array()
        .expect("source_file children must be emitted")
        .iter()
        .map(|kind| kind["type"].as_str().expect("child type name"))
        .collect();
    assert_eq!(json_child_names, document_child_names);
    assert_eq!(
        source_file_entry["children"]["multiple"],
        serde_json::Value::Bool(children.multiple)
    );
    assert_eq!(
        source_file_entry["children"]["required"],
        serde_json::Value::Bool(children.required)
    );

    // The selected tree itself satisfies the consumed child facts.
    assert_eq!(document.validate_children(), Ok(()));
}
