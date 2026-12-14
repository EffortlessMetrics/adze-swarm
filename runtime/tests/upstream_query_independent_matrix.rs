//! Gate B4 matrix (step 1 + first rows): independent Adze-vs-upstream
//! parse+query differential beyond the pilot's single-entry source.
//!
//! Each row parses the SAME source independently with generated Adze
//! (`adze_example::json_like`) and upstream tree-sitter (`tree-sitter-json`),
//! asserts hard-coded expected facts on EACH side first (no oracle-merging),
//! then compares normalized `(capture name, byte range, source text)` receipts
//! from the existing document query matcher (`matches_document`) against
//! upstream `tree_sitter::Query` captures. Node-kind spellings (`Entry` vs
//! `pair`) intentionally differ and are NOT equated here.
//!
//! Rows in this file (one focused test per row):
//! - empty object `{}`: zero entries on both sides, zero captures;
//! - multi-entry object `{"a": 1, "b": 2}`: two entries/pairs in source
//!   order with agreeing normalized captures;
//! - repeats: the same multi-entry source yields one single-capture match
//!   per repeated entry/pair, in source order, on both sides;
//! - significant whitespace/extras: newlines, indentation, and multi-space
//!   gaps around tokens still select the same entry texts on both sides.
//!
//! Documented gaps (no agreeing differential row possible; recorded here
//! instead of claimed):
//! - nested object `{"outer": {"inner": 1}}`: `json_like::Entry::value` is
//!   `\d+`-only, so generated Adze never parses it cleanly (error recovery
//!   with diagnostics) while upstream parses a nested pair. The gap test
//!   locks this boundary instead of claiming agreement. Closing it needs
//!   grammar/schema work owned outside this lane (canonical schema owners
//!   #1061/#1165/#1187); this file must NOT add language packs or modify
//!   grammars, schemas, or the matcher.
//! - whole-node text predicates: Adze `matches_document` filters
//!   `(Entry @entry)` by `#eq?` on the composite entry text, but upstream
//!   `tree-sitter-json` 0.24.8 does NOT filter `(pair) @entry` by `#eq?` or
//!   `#match?` on the composite pair text (both pairs are returned), while
//!   the same upstream `#eq?` on a leaf `(string)` capture filters
//!   correctly. Neither predicate semantics nor the upstream behavior may be
//!   changed from this lane, so no agreeing predicate row is claimed; the
//!   repeats row above is the chosen fourth matrix row ("ONE of
//!   repeats/predicates").
//! - trailing extras span: with a newline between the last value and `}`,
//!   Adze absorbs it as an extra child INSIDE the last `Entry` (e.g.
//!   `16..23` for `"b": 2\n`) while upstream keeps the pair tight at
//!   `16..22`, so normalized texts differ. The whitespace row below stays
//!   inside the agreed subset (no trailing newline before `}`); the
//!   absorption itself is reported to the document/span owner, not papered
//!   over here.
//!
//! Explicitly out of scope here (sibling lane owns validated refusal in its
//! own new file): `compile_query_validated` promotion and absent/mismatched
//! schema refusal rows. This file only ADDS tests and uses the permissive
//! `compile_query` over a test-built grammar, exactly like the pilot.

#![cfg(all(feature = "pure-rust", feature = "query", feature = "with-grammars"))]

use adze::document::{AdzeDocument, ParseOutcome};
use adze::query::matcher_v2::QueryMatcher;
use adze_ir::Grammar;
use tree_sitter::StreamingIterator;
use tree_sitter_json as ts_json;
use tree_sitter_runtime_standard as tree_sitter;

const UPSTREAM_GRAMMAR: &str = "tree-sitter-json";
const UPSTREAM_CRATE_VERSION: &str = "tree-sitter-json 0.24.8";

const EMPTY_SOURCE: &str = "{}";
const MULTI_SOURCE: &str = r#"{"a": 1, "b": 2}"#;
const WS_SOURCE: &str = "{\n  \"a\"  : 1,\n  \"b\": 2}";
const NESTED_SOURCE: &str = r#"{"outer": {"inner": 1}}"#;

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
/// the matrix queries are ever resolved, so generated leaf spellings that
/// are not valid query identifiers are never looked up.
fn matrix_query_grammar(document: &AdzeDocument) -> Grammar {
    let mut grammar = Grammar::new("json_like_matrix_query".to_string());
    for symbol in document.language().symbols() {
        grammar
            .rule_names
            .insert(symbol.symbol_id(), symbol.name().to_string());
        grammar.rules.entry(symbol.symbol_id()).or_default();
    }
    grammar
}

/// All `Entry` node ids in pre-order (source order for this grammar).
fn adze_entries_in_order(document: &AdzeDocument) -> Vec<adze::document::NodeId> {
    fn visit(node: adze::document::AdzeNode<'_>, out: &mut Vec<adze::document::NodeId>) {
        if node.kind_name() == Some("Entry") {
            out.push(node.node_id());
        }
        for index in 0..node.child_count() {
            visit(node.child(index).expect("child index in range"), out);
        }
    }
    let mut out = Vec::new();
    visit(document.tree().root(), &mut out);
    out
}

/// `(key text, value text)` for one Adze `Entry` via its named fields.
fn adze_key_value(
    document: &AdzeDocument,
    source: &str,
    entry: adze::document::NodeId,
) -> (String, String) {
    let node = document.tree().node(entry).expect("entry id resolves");
    let mut key = None;
    let mut value = None;
    for index in 0..node.child_count() {
        let child = node.child(index).expect("child index in range");
        let text = source[child.byte_range()].to_string();
        match child.field_name() {
            Some("key") => key = Some(text),
            Some("value") => value = Some(text),
            _ => {}
        }
    }
    (
        key.expect("Entry has a key field"),
        value.expect("Entry has a value field"),
    )
}

fn adze_entry_ranges(document: &AdzeDocument) -> Vec<std::ops::Range<usize>> {
    adze_entries_in_order(document)
        .iter()
        .map(|id| {
            document
                .tree()
                .node(*id)
                .expect("entry id resolves")
                .byte_range()
        })
        .collect()
}

/// All upstream `pair` nodes in pre-order (source order for this grammar).
fn upstream_pairs_in_order<'tree>(root: tree_sitter::Node<'tree>) -> Vec<tree_sitter::Node<'tree>> {
    fn visit<'tree>(node: tree_sitter::Node<'tree>, out: &mut Vec<tree_sitter::Node<'tree>>) {
        if node.kind() == "pair" {
            out.push(node);
        }
        for index in 0..node.child_count() {
            visit(node.child(index).expect("upstream child in range"), out);
        }
    }
    let mut out = Vec::new();
    visit(root, &mut out);
    out
}

fn upstream_parse(source: &str) -> (tree_sitter::Language, tree_sitter::Tree) {
    let language: tree_sitter::Language = ts_json::LANGUAGE.into();
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&language)
        .expect("upstream language loads");
    let tree = parser.parse(source, None).expect("upstream parse succeeds");
    assert!(
        !tree.root_node().has_error(),
        "{UPSTREAM_GRAMMAR} {UPSTREAM_CRATE_VERSION} parse of {source:?} is error-free"
    );
    (language, tree)
}

fn adze_captures(document: &AdzeDocument, source: &str, adze_query: &str) -> Vec<CaptureReceipt> {
    let query = adze::query::compile_query(adze_query, &matrix_query_grammar(document))
        .expect("matrix Adze query compiles");
    let matcher = QueryMatcher::new(&query, source, &[]);
    matcher
        .matches_document(document)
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
                    &source[range],
                )
            })
        })
        .collect()
}

fn upstream_captures(
    language: &tree_sitter::Language,
    tree: &tree_sitter::Tree,
    source: &str,
    upstream_query: &str,
) -> Vec<CaptureReceipt> {
    let query = tree_sitter::Query::new(language, upstream_query)
        .expect("supported upstream matrix query compiles");
    let capture_names = query.capture_names();
    let mut cursor = tree_sitter::QueryCursor::new();
    let mut out = Vec::new();
    let mut matches = cursor.matches(&query, tree.root_node(), source.as_bytes());
    while let Some(query_match) = matches.next() {
        for capture in query_match.captures {
            out.push(receipt(
                capture_names[capture.index as usize],
                capture.node.start_byte(),
                capture.node.end_byte(),
                &source[capture.node.start_byte()..capture.node.end_byte()],
            ));
        }
    }
    out
}

#[test]
fn matrix_empty_object_has_no_entries_and_no_captures_both_sides() {
    // Adze side: hard-coded facts first.
    let document = adze_example::json_like::grammar::parse_document(EMPTY_SOURCE)
        .expect("generated Adze parses the empty object");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(
        document.diagnostics().is_empty(),
        "empty object parses without diagnostics"
    );
    let root = document.tree().root();
    assert_eq!(root.kind_name(), Some("source_file"));
    assert_eq!(root.byte_range(), 0..EMPTY_SOURCE.len());
    assert!(
        adze_entries_in_order(&document).is_empty(),
        "empty object has no Adze Entry nodes"
    );

    // Upstream side: hard-coded facts first.
    let (_language, tree) = upstream_parse(EMPTY_SOURCE);
    let upstream_root = tree.root_node();
    assert_eq!(upstream_root.kind(), "document");
    assert!(
        upstream_pairs_in_order(upstream_root).is_empty(),
        "empty object has no upstream pairs"
    );

    // Normalized comparison last.
    let expected: Vec<CaptureReceipt> = Vec::new();
    assert_eq!(
        adze_captures(&document, EMPTY_SOURCE, "(Entry @entry)"),
        expected,
        "Adze selects no entry captures for the empty object"
    );
    let (language, tree) = upstream_parse(EMPTY_SOURCE);
    assert_eq!(
        upstream_captures(&language, &tree, EMPTY_SOURCE, "(pair) @entry"),
        expected,
        "{UPSTREAM_GRAMMAR} {UPSTREAM_CRATE_VERSION} receipt stays explicit"
    );
}

#[test]
fn matrix_multi_entry_object_captures_agree_in_source_order() {
    // Adze side: hard-coded facts first.
    // `{"a": 1, "b": 2}` byte map: `{`0 `"a"`1..4 `:`4 ` `5 `1`6 `,`7
    // ` `8 `"b"`9..12 `:`12 ` `13 `2`14 `}`15.
    let document = adze_example::json_like::grammar::parse_document(MULTI_SOURCE)
        .expect("generated Adze parses the multi-entry object");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(
        document.diagnostics().is_empty(),
        "multi-entry source parses without diagnostics"
    );
    assert_eq!(
        adze_entry_ranges(&document),
        vec![1..7, 9..15],
        "Adze Entry ranges are tight around key..value in source order"
    );
    let entries = adze_entries_in_order(&document);
    assert_eq!(
        adze_key_value(&document, MULTI_SOURCE, entries[0]),
        ("\"a\"".to_string(), "1".to_string())
    );
    assert_eq!(
        adze_key_value(&document, MULTI_SOURCE, entries[1]),
        ("\"b\"".to_string(), "2".to_string())
    );

    // Upstream side: hard-coded facts first.
    let (_language, tree) = upstream_parse(MULTI_SOURCE);
    let pairs = upstream_pairs_in_order(tree.root_node());
    assert_eq!(pairs.len(), 2, "upstream sees exactly two pairs");
    assert_eq!((pairs[0].start_byte(), pairs[0].end_byte()), (1, 7));
    assert_eq!((pairs[1].start_byte(), pairs[1].end_byte()), (9, 15));
    for (pair, (key_text, value_text)) in pairs.iter().zip([("\"a\"", "1"), ("\"b\"", "2")]) {
        let key = pair
            .child_by_field_name("key")
            .expect("upstream pair has key");
        let value = pair
            .child_by_field_name("value")
            .expect("upstream pair has value");
        assert_eq!(key.kind(), "string");
        assert_eq!(value.kind(), "number");
        assert_eq!(&MULTI_SOURCE[key.start_byte()..key.end_byte()], key_text);
        assert_eq!(
            &MULTI_SOURCE[value.start_byte()..value.end_byte()],
            value_text
        );
    }

    // Normalized comparison last: repeats surface as one capture per
    // entry/pair, in source order, on both sides.
    let expected = vec![
        receipt("entry", 1, 7, r#""a": 1"#),
        receipt("entry", 9, 15, r#""b": 2"#),
    ];
    let adze = adze_captures(&document, MULTI_SOURCE, "(Entry @entry)");
    assert_eq!(adze, expected, "Adze selects both entries in source order");
    let (language, tree) = upstream_parse(MULTI_SOURCE);
    let upstream = upstream_captures(&language, &tree, MULTI_SOURCE, "(pair) @entry");
    assert_eq!(
        upstream, expected,
        "{UPSTREAM_GRAMMAR} {UPSTREAM_CRATE_VERSION} receipt stays explicit"
    );
    assert_eq!(
        adze, upstream,
        "independent parses yield agreeing ordered captures"
    );
}

#[test]
fn matrix_nested_object_is_grammar_gap_adze_rejects_upstream_parses() {
    // `{"outer": {"inner": 1}}` byte map: `{`0 `"outer"`1..8 `:`8 ` `9
    // `{`10 `"inner"`11..18 `:`18 ` `19 `1`20 `}`21 `}`22.
    // Adze side: `json_like::Entry::value` is `\d+`-only, so the nested
    // object value is outside the generated grammar. The generated parser
    // error-recovers with diagnostics instead of a clean parse; either an
    // `Err` or a non-`Complete` document with diagnostics locks the gap.
    if let Ok(document) = adze_example::json_like::grammar::parse_document(NESTED_SOURCE) {
        assert_ne!(
            document.outcome(),
            ParseOutcome::Complete,
            "nested object must not parse cleanly with generated Adze"
        );
        assert!(
            !document.diagnostics().is_empty(),
            "Adze recovery must leave diagnostics for the nested value"
        );
    }

    // Upstream side: hard-coded nested-pair facts first.
    let (_language, tree) = upstream_parse(NESTED_SOURCE);
    let pairs = upstream_pairs_in_order(tree.root_node());
    assert_eq!(pairs.len(), 2, "upstream sees outer and inner pairs");
    assert_eq!((pairs[0].start_byte(), pairs[0].end_byte()), (1, 22));
    assert_eq!((pairs[1].start_byte(), pairs[1].end_byte()), (11, 21));
    let outer_value = pairs[0]
        .child_by_field_name("value")
        .expect("outer pair has value");
    assert_eq!(outer_value.kind(), "object");
    assert_eq!(
        &NESTED_SOURCE[outer_value.start_byte()..outer_value.end_byte()],
        r#"{"inner": 1}"#
    );
    let inner_key = pairs[1]
        .child_by_field_name("key")
        .expect("inner pair has key");
    let inner_value = pairs[1]
        .child_by_field_name("value")
        .expect("inner pair has value");
    assert_eq!(
        &NESTED_SOURCE[inner_key.start_byte()..inner_key.end_byte()],
        r#""inner""#
    );
    assert_eq!(inner_value.kind(), "number");
    assert_eq!(
        &NESTED_SOURCE[inner_value.start_byte()..inner_value.end_byte()],
        "1"
    );

    // No normalized capture comparison is claimed for this row: Adze has no
    // tree to query. Promoting this row needs grammar/schema work owned
    // outside this lane; see the file header.
}

#[test]
fn matrix_significant_whitespace_extras_captures_agree() {
    // Adze side: hard-coded facts first.
    // WS_SOURCE byte map: `{`0 `\n`1 `  `2..4 `"a"`4..7 `  `7..9 `:`9
    // ` `10 `1`11 `,`12 `\n`13 `  `14..16 `"b"`16..19 `:`19 ` `20
    // `2`21 `}`22. Newlines, indentation, and multi-space gaps are extras.
    let document = adze_example::json_like::grammar::parse_document(WS_SOURCE)
        .expect("generated Adze parses the whitespace-heavy object");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(
        document.diagnostics().is_empty(),
        "whitespace-heavy source parses without diagnostics"
    );
    assert_eq!(
        adze_entry_ranges(&document),
        vec![4..12, 16..22],
        "extras do not leak into Adze Entry ranges"
    );
    let entries = adze_entries_in_order(&document);
    assert_eq!(
        adze_key_value(&document, WS_SOURCE, entries[0]),
        ("\"a\"".to_string(), "1".to_string())
    );
    assert_eq!(
        adze_key_value(&document, WS_SOURCE, entries[1]),
        ("\"b\"".to_string(), "2".to_string())
    );

    // Upstream side: hard-coded facts first.
    let (_language, tree) = upstream_parse(WS_SOURCE);
    let pairs = upstream_pairs_in_order(tree.root_node());
    assert_eq!(pairs.len(), 2, "upstream sees exactly two pairs");
    assert_eq!((pairs[0].start_byte(), pairs[0].end_byte()), (4, 12));
    assert_eq!((pairs[1].start_byte(), pairs[1].end_byte()), (16, 22));

    // Normalized comparison last.
    let expected = vec![
        receipt("entry", 4, 12, "\"a\"  : 1"),
        receipt("entry", 16, 22, "\"b\": 2"),
    ];
    let adze = adze_captures(&document, WS_SOURCE, "(Entry @entry)");
    assert_eq!(
        adze, expected,
        "Adze entry texts are stable under significant whitespace"
    );
    let (language, tree) = upstream_parse(WS_SOURCE);
    let upstream = upstream_captures(&language, &tree, WS_SOURCE, "(pair) @entry");
    assert_eq!(
        upstream, expected,
        "{UPSTREAM_GRAMMAR} {UPSTREAM_CRATE_VERSION} receipt stays explicit"
    );
    assert_eq!(
        adze, upstream,
        "independent parses yield agreeing captures despite extras"
    );
}

#[test]
fn matrix_repeated_entries_yield_one_match_each_in_source_order() {
    // Adze side: hard-coded match structure first. One document match per
    // repeated `Entry`, each carrying exactly one `entry` capture.
    let document = adze_example::json_like::grammar::parse_document(MULTI_SOURCE)
        .expect("generated Adze parses the multi-entry object");
    let query = adze::query::compile_query("(Entry @entry)", &matrix_query_grammar(&document))
        .expect("matrix Adze repeats query compiles");
    let matches = QueryMatcher::new(&query, MULTI_SOURCE, &[]).matches_document(&document);
    assert_eq!(matches.len(), 2, "one Adze match per repeated Entry");
    let mut adze_per_match = Vec::new();
    for (query_match, range) in matches.iter().zip([1..7_usize, 9..15_usize]) {
        assert_eq!(
            query_match.captures.len(),
            1,
            "each repeated entry contributes exactly one capture"
        );
        let capture = &query_match.captures[0];
        assert_eq!(query.capture_names()[capture.index as usize], "entry");
        let node = document
            .tree()
            .node(capture.node_id)
            .expect("captured id resolves");
        assert_eq!(node.byte_range(), range.start..range.end);
        adze_per_match.push(vec![receipt(
            "entry",
            range.start,
            range.end,
            &MULTI_SOURCE[range],
        )]);
    }
    assert_eq!(
        adze_per_match,
        vec![
            vec![receipt("entry", 1, 7, r#""a": 1"#)],
            vec![receipt("entry", 9, 15, r#""b": 2"#)],
        ],
        "Adze per-match receipts stay explicit in source order"
    );

    // Upstream side: hard-coded match structure first.
    let (language, tree) = upstream_parse(MULTI_SOURCE);
    let upstream_query = tree_sitter::Query::new(&language, "(pair) @entry")
        .expect("supported upstream matrix query compiles");
    let capture_names = upstream_query.capture_names();
    let mut cursor = tree_sitter::QueryCursor::new();
    let mut upstream_per_match = Vec::new();
    let mut matches = cursor.matches(&upstream_query, tree.root_node(), MULTI_SOURCE.as_bytes());
    while let Some(query_match) = matches.next() {
        assert_eq!(
            query_match.captures.len(),
            1,
            "each repeated pair contributes exactly one capture"
        );
        upstream_per_match.push(
            query_match
                .captures
                .iter()
                .map(|capture| {
                    receipt(
                        capture_names[capture.index as usize],
                        capture.node.start_byte(),
                        capture.node.end_byte(),
                        &MULTI_SOURCE[capture.node.start_byte()..capture.node.end_byte()],
                    )
                })
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(
        upstream_per_match, adze_per_match,
        "{UPSTREAM_GRAMMAR} {UPSTREAM_CRATE_VERSION} repeats agree per match"
    );
}
