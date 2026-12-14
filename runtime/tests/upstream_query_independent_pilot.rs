//! Gate B4 pilot: ONE grammar parsed independently by generated Adze and
//! upstream tree-sitter, with selected-tree facts compared before normalized
//! query captures run through the existing document query matcher.
//!
//! Scope of this pilot (deliberately bounded):
//! - Grammar: `adze_example::json_like` (generated Adze) against
//!   `tree-sitter-json` (upstream). No new language packs are added.
//! - Source: a single entry, `{"answer": 42}`, valid in both grammars.
//! - Adze captures come from `QueryMatcher::matches_document` on the real
//!   parsed `AdzeDocument`. Upstream captures come from upstream
//!   `tree_sitter::Query` on the upstream tree. Normalization compares
//!   (capture name, byte range, source text) only: node-kind spellings
//!   (`Entry` vs `pair`) intentionally differ and are NOT equated here.
//! - This file only ADDS tests. It does not modify the matcher, schemas,
//!   grammar definitions, or compatibility adapters.
//!
//! What this pilot explicitly does NOT prove (no schema-bound refusal yet):
//! - Query compilation here uses the permissive `compile_query` over a
//!   test-built grammar; it does not exercise `compile_query_validated`
//!   refusal on absent/mismatched schemas (#861 still requires that).
//! - No repeats, rollback, regex/any-of predicates, UTF-8 edge bytes,
//!   aliases, extras-as-captures, missing fields, root/range options, or
//!   capture-ordering matrix. Those belong to the full matrix below.
//! - The pre-existing `upstream_query_differential` matcher-only comparison
//!   keeps its actual (imported-tree) claim; nothing here relabels it.
//!
//! Extension plan to the full Gate B4 matrix:
//! 1. Add one source per bounded shape (empty object, multi-entry, nested
//!    whitespace/extras) asserting independent expected facts per source.
//! 2. Promote each query to `compile_query_validated` and add refusal rows
//!    for absent/mismatched schemas (the still-open #861 boundary).
//! 3. Grow the capture matrix toward repeats, rollback, predicates, UTF-8,
//!    aliases, extras, and missing fields, one focused test per row.
//! 4. Only then consider further grammars whose upstream counterparts are
//!    already vendored; never add new language packs for this gate.

#![cfg(all(feature = "pure-rust", feature = "query", feature = "with-grammars"))]

use adze::document::{AdzeDocument, ParseOutcome};
use adze::query::matcher_v2::QueryMatcher;
use adze_ir::Grammar;
use tree_sitter::StreamingIterator;
use tree_sitter_json as ts_json;
use tree_sitter_runtime_standard as tree_sitter;

const SOURCE: &str = r#"{"answer": 42}"#;
const UPSTREAM_GRAMMAR: &str = "tree-sitter-json";
const UPSTREAM_CRATE_VERSION: &str = "tree-sitter-json 0.24.8";

/// Normalized capture: kind spellings differ across grammars by design.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CaptureReceipt {
    name: String,
    start_byte: usize,
    end_byte: usize,
    text: String,
}

fn receipt(
    name: impl Into<String>,
    start_byte: usize,
    end_byte: usize,
    text: impl Into<String>,
) -> CaptureReceipt {
    CaptureReceipt {
        name: name.into(),
        start_byte,
        end_byte,
        text: text.into(),
    }
}

/// Query grammar over the document's own language facts. Only names used by
/// the pilot query are ever resolved, so generated leaf spellings that are
/// not valid query identifiers are never looked up.
fn pilot_query_grammar(document: &AdzeDocument) -> Grammar {
    let mut grammar = Grammar::new("json_like_pilot_query".to_string());
    for symbol in document.language().symbols() {
        grammar
            .rule_names
            .insert(symbol.symbol_id(), symbol.name().to_string());
        grammar.rules.entry(symbol.symbol_id()).or_default();
    }
    grammar
}

/// (field name, byte range, text) for the direct children of one node.
fn child_facts(
    document: &AdzeDocument,
    node_id: adze::document::NodeId,
) -> Vec<(String, std::ops::Range<usize>, String)> {
    let tree = document.tree();
    let node = tree.node(node_id).expect("node id resolves");
    let mut facts = Vec::new();
    for index in 0..node.child_count() {
        let child = node.child(index).expect("child index in range");
        facts.push((
            child.field_name().unwrap_or("<none>").to_string(),
            child.byte_range(),
            SOURCE[child.byte_range()].to_string(),
        ));
    }
    facts
}

fn adze_entry_node(document: &AdzeDocument) -> adze::document::NodeId {
    let mut pending = vec![document.tree().root()];
    let mut entries = Vec::new();
    while let Some(node) = pending.pop() {
        if node.kind_name() == Some("Entry") {
            entries.push(node.node_id());
        }
        for index in (0..node.child_count()).rev() {
            pending.push(node.child(index).expect("child index in range"));
        }
    }
    assert_eq!(entries.len(), 1, "pilot source has exactly one Adze Entry");
    entries[0]
}

#[test]
fn pilot_parses_same_source_independently_with_expected_tree_facts() {
    // Independent parse 1: generated Adze.
    let document = adze_example::json_like::grammar::parse_document(SOURCE)
        .expect("generated Adze parse succeeds");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(
        document.diagnostics().is_empty(),
        "pilot source parses without diagnostics"
    );
    let root = document.tree().root();
    assert_eq!(root.kind_name(), Some("source_file"));
    assert_eq!(root.byte_range(), 0..SOURCE.len());
    let entry_id = adze_entry_node(&document);
    let entry = document.tree().node(entry_id).expect("entry id resolves");
    assert_eq!(entry.byte_range(), 1..13);
    assert_eq!(
        child_facts(&document, entry_id),
        vec![
            ("key".to_string(), 1..9, r#""answer""#.to_string()),
            ("_colon".to_string(), 9..10, ":".to_string()),
            ("<none>".to_string(), 10..11, " ".to_string()),
            ("value".to_string(), 11..13, "42".to_string()),
        ]
    );

    // Independent parse 2: upstream tree-sitter.
    let language: tree_sitter::Language = ts_json::LANGUAGE.into();
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&language)
        .expect("upstream language loads");
    let tree = parser.parse(SOURCE, None).expect("upstream parse succeeds");
    let upstream_root = tree.root_node();
    assert!(
        !upstream_root.has_error(),
        "{UPSTREAM_GRAMMAR} {UPSTREAM_CRATE_VERSION} pilot parse is error-free"
    );
    assert_eq!(upstream_root.kind(), "document");
    let mut pairs = Vec::new();
    let mut pending = vec![upstream_root];
    while let Some(node) = pending.pop() {
        if node.kind() == "pair" {
            pairs.push(node);
        }
        let mut children = Vec::new();
        for index in 0..node.child_count() {
            children.push(node.child(index).expect("upstream child in range"));
        }
        for child in children.into_iter().rev() {
            pending.push(child);
        }
    }
    assert_eq!(pairs.len(), 1, "pilot source has exactly one upstream pair");
    let pair = pairs[0];
    assert_eq!(pair.start_byte(), 1);
    assert_eq!(pair.end_byte(), 13);
    let key = pair
        .child_by_field_name("key")
        .expect("upstream pair has key");
    let value = pair
        .child_by_field_name("value")
        .expect("upstream pair has value");
    assert_eq!(key.kind(), "string");
    assert_eq!(&SOURCE[key.start_byte()..key.end_byte()], r#""answer""#);
    assert_eq!(value.kind(), "number");
    assert_eq!(&SOURCE[value.start_byte()..value.end_byte()], "42");

    // Selected-tree facts agree before any query runs.
    assert_eq!(entry.byte_range(), pair.start_byte()..pair.end_byte());
    assert_eq!(
        &SOURCE[key.start_byte()..key.end_byte()],
        &SOURCE[1..9],
        "both trees select the same key text"
    );
    assert_eq!(
        &SOURCE[value.start_byte()..value.end_byte()],
        &SOURCE[11..13],
        "both trees select the same value text"
    );
}

#[test]
fn pilot_document_matcher_captures_agree_with_upstream_query() {
    let expected = vec![receipt("entry", 1, 13, r#""answer": 42"#)];

    // Adze side: existing document query matcher over the Adze parse.
    let document = adze_example::json_like::grammar::parse_document(SOURCE)
        .expect("generated Adze parse succeeds");
    let query = adze::query::compile_query("(Entry @entry)", &pilot_query_grammar(&document))
        .expect("pilot Adze query compiles");
    let matcher = QueryMatcher::new(&query, SOURCE, &[]);
    let adze_captures: Vec<CaptureReceipt> = matcher
        .matches_document(&document)
        .iter()
        .flat_map(|query_match| {
            query_match.captures.iter().map(|capture| {
                let node = document
                    .tree()
                    .node(capture.node_id)
                    .expect("captured id resolves");
                let range = node.byte_range();
                receipt(
                    query.capture_names()[capture.index as usize],
                    range.start,
                    range.end,
                    &SOURCE[range],
                )
            })
        })
        .collect();
    assert_eq!(
        adze_captures, expected,
        "document matcher selects the Adze Entry"
    );

    // Upstream side: upstream query over the upstream parse.
    let language: tree_sitter::Language = ts_json::LANGUAGE.into();
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&language)
        .expect("upstream language loads");
    let tree = parser.parse(SOURCE, None).expect("upstream parse succeeds");
    assert!(!tree.root_node().has_error());
    let upstream_query = tree_sitter::Query::new(&language, "(pair) @entry")
        .expect("supported upstream pilot query compiles");
    let capture_names = upstream_query.capture_names();
    let mut cursor = tree_sitter::QueryCursor::new();
    let mut upstream_captures = Vec::new();
    let mut matches = cursor.matches(&upstream_query, tree.root_node(), SOURCE.as_bytes());
    while let Some(query_match) = matches.next() {
        for capture in query_match.captures {
            upstream_captures.push(receipt(
                capture_names[capture.index as usize],
                capture.node.start_byte(),
                capture.node.end_byte(),
                &SOURCE[capture.node.start_byte()..capture.node.end_byte()],
            ));
        }
    }
    assert_eq!(
        upstream_captures, expected,
        "{UPSTREAM_GRAMMAR} {UPSTREAM_CRATE_VERSION} receipt stays explicit"
    );
    assert_eq!(
        adze_captures, upstream_captures,
        "independent parses yield agreeing normalized captures"
    );
}

#[test]
fn pilot_document_matcher_predicate_filters_entry() {
    let document = adze_example::json_like::grammar::parse_document(SOURCE)
        .expect("generated Adze parse succeeds");
    let grammar = pilot_query_grammar(&document);

    let query = adze::query::compile_query(
        "(Entry @entry)\n(#eq? @entry \"\\\"answer\\\": 42\")",
        &grammar,
    )
    .expect("predicate pilot query compiles");
    let matches = QueryMatcher::new(&query, SOURCE, &[]).matches_document(&document);
    assert_eq!(matches.len(), 1, "entry text satisfies the predicate");
    assert_eq!(matches[0].captures.len(), 1);

    let query = adze::query::compile_query("(Entry @entry)\n(#eq? @entry \"nope\")", &grammar)
        .expect("negative predicate pilot query compiles");
    assert!(
        QueryMatcher::new(&query, SOURCE, &[])
            .matches_document(&document)
            .is_empty(),
        "non-matching predicate text selects nothing"
    );
}
