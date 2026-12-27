//! Independent Adze and upstream Tree-sitter parses and queries (#861, #870).
//!
//! Generated `json_like` and `tree-sitter-json` parse the same input. Each
//! selected tree has its own expected facts. Compare capture names, byte
//! ranges and text across grammars whose kind names differ (`Entry`, `pair`).
//! The matrix covers empty and repeated entries, whitespace and trailing
//! extras (#1463), UTF-8, predicates, and root and range selection.
//!
//! Nested objects remain outside this common grammar subset. The Adze
//! example accepts only decimal digits as values. Its recovery on a nested
//! object is checked separately from upstream's successful parse.
//!
//! Upstream predicates must be grouped with their target, as in
//! `((pair) @entry (#eq? @entry "…"))`. The ungrouped form declares two
//! patterns and leaves the first unfiltered. Adze accepts the group too, and
//! attaches an ungrouped predicate to the preceding pattern.

#![cfg(all(feature = "pure-rust", feature = "query", feature = "with-grammars"))]

use adze::document::{AdzeDocument, ParseOutcome};
use adze::query::compile_query_for_document;
use adze::query::matcher_v2::QueryMatcher;
use tree_sitter::StreamingIterator;
use tree_sitter_json as ts_json;
use tree_sitter_runtime_standard as tree_sitter;

const UPSTREAM_GRAMMAR: &str = "tree-sitter-json";
const UPSTREAM_CRATE_VERSION: &str = "tree-sitter-json 0.24.8";

const EMPTY_SOURCE: &str = "{}";
const MULTI_SOURCE: &str = r#"{"a": 1, "b": 2}"#;
const WS_SOURCE: &str = "{\n  \"a\"  : 1,\n  \"b\": 2}";
const NESTED_SOURCE: &str = r#"{"outer": {"inner": 1}}"#;
/// `WS_SOURCE` with one newline extra before the closing delimiter. Byte map:
/// `{`0 `\n`1 `  `2..4 `"a"`4..7 `  `7..9 `:`9 ` `10 `1`11 `,`12 `\n`13
/// `  `14..16 `"b"`16..19 `:`19 ` `20 `2`21 `\n`22 `}`23.
const TRAILING_EXTRA_SOURCE: &str = "{\n  \"a\"  : 1,\n  \"b\": 2\n}";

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

fn adze_captures(document: &AdzeDocument, adze_query: &str) -> Vec<CaptureReceipt> {
    let query =
        compile_query_for_document(adze_query, document).expect("matrix Adze query compiles");
    let source = document.source_text();
    query
        .matches_document(document)
        .expect("the selected document has the query's schema")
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
    assert_eq!(
        query.pattern_count(),
        1,
        "the predicate must belong to its capture"
    );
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

/// A comma separates two runs of Entry children. Leading punctuation must
/// not win a zero-width star before the first entry. Neither parser joins
/// the runs across the comma. A sequence can name both siblings.
#[test]
fn matrix_quantified_fields_start_at_the_first_entry_after_punctuation() {
    let source = TRAILING_EXTRA_SOURCE;
    let (language, tree) = upstream_parse(source);
    let document = adze_example::json_like::grammar::parse_document(source).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    let first = receipt("entry", 4, 12, r#""a"  : 1"#);
    for suffix in ["+", "*"] {
        let upstream = format!("(object (pair){suffix} @entry)");
        assert_eq!(
            upstream_captures(&language, &tree, source, &upstream),
            std::slice::from_ref(&first)
        );
        for prefix in ["", "entries: "] {
            let query = format!("(Object {prefix}(Entry @entry){suffix})");
            assert_eq!(
                adze_captures(&document, &query),
                std::slice::from_ref(&first),
                "{query}"
            );
        }
    }

    // A successful empty match is different from no match.
    let empty = adze_example::json_like::grammar::parse_document(EMPTY_SOURCE).unwrap();
    for (suffix, count) in [("*", 1), ("+", 0)] {
        let query = format!("(Object entries: (Entry @entry){suffix})");
        let checked = compile_query_for_document(&query, &empty).unwrap();
        let found = checked.matches_document(&empty).unwrap();
        assert_eq!(found.len(), count, "{query}");
        assert!(found.iter().all(|m| m.captures.is_empty()));
    }
}

#[test]
fn matrix_entry_anchors_ignore_braces_and_commas_but_never_skip_a_named_sibling() {
    let source = TRAILING_EXTRA_SOURCE;
    let (language, tree) = upstream_parse(source);
    let document = adze_example::json_like::grammar::parse_document(source).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    let first = receipt("e", 4, 12, r#""a"  : 1"#);
    let last = receipt("e", 16, 22, r#""b": 2"#);
    for (upstream, query, expected) in [
        (
            "(object . (pair) @e)",
            "(Object . entries: (Entry @e))",
            vec![first.clone()],
        ),
        (
            "(object (pair) @e .)",
            "(Object entries: (Entry @e) .)",
            vec![last.clone()],
        ),
        ("(object . (pair) @e .)", "(Object . (Entry @e) .)", vec![]),
        (
            "(object (pair)+ @e .)",
            "(Object entries: (Entry @e)+ .)",
            vec![last.clone()],
        ),
        (
            "(object (pair)* @e .)",
            "(Object entries: (Entry @e)* .)",
            vec![last.clone()],
        ),
        (
            "(object . (pair) @e . (pair) @e .)",
            "(Object . entries: (Entry @e) . entries: (Entry @e) .)",
            vec![first.clone(), last.clone()],
        ),
        (
            r#"(object . "{" . (pair) @e . "," . (pair) @e . "}" .)"#,
            r#"(Object . "{" . (Entry @e) . "," . (Entry @e) . "}" .)"#,
            vec![first, last],
        ),
    ] {
        assert_eq!(
            upstream_captures(&language, &tree, source, upstream),
            expected,
            "{upstream}"
        );
        assert_eq!(adze_captures(&document, query), expected, "{query}");
    }
}

#[test]
fn checked_repeated_fields_reconsider_the_original_delimiter_after_failed_suffixes() {
    // Each entry is a separate run. The brace is reachable only if all
    // three repetitions commit zero captures at the original cursor.
    let source = format!("{{{}}}", [r#""a":1"#; 64].join(","));
    let doc = adze_example::json_like::grammar::parse_document(&source).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    let stars = "entries: (Entry @e)* ".repeat(3);
    let pattern = format!("(Object {stars}\"{{\")");
    let q = compile_query_for_document(&pattern, &doc).unwrap();
    let found = q.matches_document(&doc).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].captures.is_empty());

    let pattern = format!("(Object {stars}.)");
    let q = compile_query_for_document(&pattern, &doc).unwrap();
    let found = q.matches_document(&doc).unwrap();
    assert_eq!(found.len(), 1);
    let starts = found[0]
        .captures
        .iter()
        .map(|cap| doc.tree().node(cap.node_id).unwrap().byte_range().start)
        .collect::<Vec<_>>();
    assert_eq!(starts, [1, 7, 379]);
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
    let (language, tree) = upstream_parse(EMPTY_SOURCE);
    let upstream_root = tree.root_node();
    assert_eq!(upstream_root.kind(), "document");
    assert!(
        upstream_pairs_in_order(upstream_root).is_empty(),
        "empty object has no upstream pairs"
    );

    // Normalized comparison last.
    let expected: Vec<CaptureReceipt> = Vec::new();
    assert_eq!(
        adze_captures(&document, "(Entry @entry)"),
        expected,
        "Adze selects no entry captures for the empty object"
    );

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
    let (language, tree) = upstream_parse(MULTI_SOURCE);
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
    let adze = adze_captures(&document, "(Entry @entry)");
    assert_eq!(adze, expected, "Adze selects both entries in source order");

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
    let (language, tree) = upstream_parse(WS_SOURCE);
    let pairs = upstream_pairs_in_order(tree.root_node());
    assert_eq!(pairs.len(), 2, "upstream sees exactly two pairs");
    assert_eq!((pairs[0].start_byte(), pairs[0].end_byte()), (4, 12));
    assert_eq!((pairs[1].start_byte(), pairs[1].end_byte()), (16, 22));

    // Normalized comparison last.
    let expected = vec![
        receipt("entry", 4, 12, "\"a\"  : 1"),
        receipt("entry", 16, 22, "\"b\": 2"),
    ];
    let adze = adze_captures(&document, "(Entry @entry)");
    assert_eq!(
        adze, expected,
        "Adze entry texts are stable under significant whitespace"
    );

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
fn matrix_trailing_extra_does_not_extend_last_entry_span() {
    // Adze side: hard-coded facts first. A newline between the last value
    // and `}` is a sibling extra, not part of the last `Entry` (#1463).
    let document = adze_example::json_like::grammar::parse_document(TRAILING_EXTRA_SOURCE)
        .expect("generated Adze parses the trailing-extra object");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(
        document.diagnostics().is_empty(),
        "trailing-extra source parses without diagnostics"
    );
    assert_eq!(
        adze_entry_ranges(&document),
        vec![4..12, 16..22],
        "the last Entry ends at its own value, not at the trailing newline"
    );
    let entries = adze_entries_in_order(&document);
    let last_entry = document
        .tree()
        .node(*entries.last().expect("two entries were selected"))
        .expect("last entry id resolves");
    assert_eq!(
        last_entry.point_range(),
        adze::document::PointRange::from_byte_range(TRAILING_EXTRA_SOURCE, 16..22),
        "the last Entry ends at row 2 column 8, before the newline"
    );
    assert_eq!(
        &TRAILING_EXTRA_SOURCE[last_entry.byte_range()],
        "\"b\": 2",
        "last Entry text excludes the trailing extra"
    );
    // The newline extra stays reachable and flagged, beside the entries
    // container that owns the last `Entry`, immediately before `}`.
    let extras: Vec<_> = (0..document.tree().node_count())
        .filter_map(|index| {
            let node = document
                .tree()
                .node(adze::document::NodeId::new(index))
                .expect("node index in range");
            node.is_extra().then_some(node)
        })
        .filter(|node| node.byte_range() == (22..23))
        .collect();
    assert_eq!(extras.len(), 1, "exactly one extra covers the newline");
    let trailing_extra = extras[0];
    assert_eq!(
        trailing_extra.utf8_text().expect("extra text is UTF-8"),
        "\n"
    );
    let extra_parent = trailing_extra.parent().expect("extra has a parent");
    assert_eq!(
        extra_parent.kind_name(),
        Some("Object"),
        "the trailing extra is a child of the enclosing object"
    );
    let extra_index = trailing_extra
        .child_index()
        .expect("extra is a child of its parent");
    assert_eq!(
        extra_parent
            .child(extra_index + 1)
            .expect("closing delimiter follows the extra")
            .kind_name(),
        Some("}"),
        "the extra sits immediately before the closing delimiter"
    );
    // The generated document exposes each concrete item as an entries
    // edge. The full list extent is unchanged after removing the helper.
    let previous = extra_parent.child(extra_index - 1).unwrap();
    assert_eq!(previous.node_id(), last_entry.node_id());
    assert_eq!(previous.field_name(), Some("entries"));
    assert_eq!(previous.byte_range(), 16..22);
    let first = document.tree().node(entries[0]).unwrap();
    assert_eq!(first.start_byte()..previous.end_byte(), 4..22);

    // The facts-only descriptor retains the original container edge.
    let physical = adze::__private::parse_document_with_descriptor(
        TRAILING_EXTRA_SOURCE,
        &adze_example::json_like::grammar::LANGUAGE_DESCRIPTOR,
        "json_like",
    )
    .expect("facts-only descriptor parses the same input");
    let physical_extra = (0..physical.tree().node_count())
        .filter_map(|i| physical.tree().node(adze::document::NodeId::new(i)))
        .find(|node| node.is_extra() && node.byte_range() == (22..23))
        .expect("the physical document keeps the newline");
    let container = physical_extra
        .parent()
        .unwrap()
        .child(physical_extra.child_index().unwrap() - 1)
        .expect("entries container precedes the extra");
    assert_eq!(container.kind_name(), Some("Object_entries_vec_contents"));
    assert_eq!(container.byte_range(), 4..22);
    // No node inside the last `Entry` subtree reaches past its own end.
    let last_entry_end = last_entry.end_byte();
    let mut pending = vec![last_entry.node_id()];
    while let Some(node_id) = pending.pop() {
        let node = document.tree().node(node_id).expect("subtree id resolves");
        assert!(
            node.end_byte() <= last_entry_end,
            "{} inside the last Entry ends at {} beyond {}",
            node.kind_name().unwrap_or("<anon>"),
            node.end_byte(),
            last_entry_end
        );
        pending.extend(
            (0..node.child_count())
                .filter_map(|index| node.child(index).map(|child| child.node_id())),
        );
    }

    // Upstream side: hard-coded facts first.
    let (language, tree) = upstream_parse(TRAILING_EXTRA_SOURCE);
    let pairs = upstream_pairs_in_order(tree.root_node());
    assert_eq!(pairs.len(), 2, "upstream sees exactly two pairs");
    assert_eq!((pairs[0].start_byte(), pairs[0].end_byte()), (4, 12));
    assert_eq!(
        (pairs[1].start_byte(), pairs[1].end_byte()),
        (16, 22),
        "upstream keeps the pair tight before the trailing newline"
    );

    // Normalized comparison: the differential receipt is now agreeing.
    let expected = vec![
        receipt("entry", 4, 12, "\"a\"  : 1"),
        receipt("entry", 16, 22, "\"b\": 2"),
    ];
    let adze = adze_captures(&document, "(Entry @entry)");
    assert_eq!(
        adze, expected,
        "Adze capture text excludes the trailing extra"
    );

    let upstream = upstream_captures(&language, &tree, TRAILING_EXTRA_SOURCE, "(pair) @entry");
    assert_eq!(
        upstream, expected,
        "{UPSTREAM_GRAMMAR} {UPSTREAM_CRATE_VERSION} receipt stays explicit"
    );
    assert_eq!(
        adze, upstream,
        "independent parses yield agreeing captures across the trailing extra"
    );

    // Document JSON carries the same corrected range and extra flag.
    #[cfg(feature = "serialization")]
    {
        fn entry_ranges(node: &serde_json::Value, out: &mut Vec<(usize, usize)>) {
            if let Some(object) = node.as_object() {
                if object.get("kind").and_then(|kind| kind.as_str()) == Some("Entry") {
                    let range = object.get("range").expect("entry range");
                    out.push((
                        range["start_byte"].as_u64().expect("start byte") as usize,
                        range["end_byte"].as_u64().expect("end byte") as usize,
                    ));
                }
                if let Some(children) = object.get("children").and_then(|value| value.as_array()) {
                    for child in children {
                        entry_ranges(&child["node"], out);
                    }
                }
            }
        }
        let json = document.to_json_value();
        let root = json
            .get("tree")
            .and_then(|tree| tree.get("root"))
            .expect("document JSON exposes the tree root");
        let mut ranges = Vec::new();
        entry_ranges(root, &mut ranges);
        assert_eq!(
            ranges,
            vec![(4, 12), (16, 22)],
            "document JSON agrees with the native span"
        );
        assert!(
            json.to_string().contains("\"extra\":true"),
            "document JSON still flags the trailing extra"
        );
    }

    // The Tree-sitter compatibility projection shares the document ranges.
    #[cfg(feature = "ts-compat")]
    {
        use adze::ts_compat::{Language, Parser};
        let language = std::sync::Arc::new(Language::from_ts_language(
            "json_like",
            &adze_example::json_like::grammar::LANGUAGE,
        ));
        let mut parser = Parser::new();
        parser
            .set_language(language)
            .expect("json_like ts-compat language loads");
        let tree = parser
            .parse(TRAILING_EXTRA_SOURCE, None)
            .expect("ts-compat parses the trailing-extra object");
        let root = tree.root_node();
        let mut entry_spans = Vec::new();
        let mut pending = vec![root];
        while let Some(node) = pending.pop() {
            if node.kind() == "Entry" {
                entry_spans.push((node.start_byte(), node.end_byte()));
            }
            pending.extend(
                (0..node.child_count())
                    .rev()
                    .filter_map(|index| node.child(index)),
            );
        }
        assert_eq!(
            entry_spans,
            vec![(4, 12), (16, 22)],
            "ts-compat Entry ranges exclude the trailing extra"
        );
        assert_eq!(
            root.to_sexp(),
            "(source_file (Object entries: (Object_entries_vec_contents \
             Object_entries_vec_element: (Entry) \
             Object_entries_vec_element: (Entry))))",
            "ts-compat S-expression keeps the selected named shape"
        );
    }
}

#[test]
fn matrix_repeated_entries_yield_one_match_each_in_source_order() {
    // Adze side: hard-coded match structure first. One document match per
    // repeated `Entry`, each carrying exactly one `entry` capture.
    let document = adze_example::json_like::grammar::parse_document(MULTI_SOURCE)
        .expect("generated Adze parses the multi-entry object");
    let query = compile_query_for_document("(Entry @entry)", &document)
        .expect("matrix Adze repeats query compiles");
    let matches = query.matches_document(&document).unwrap();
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
const UTF8_SOURCE: &str = "{\n \"é\": 1,\n \"東京\": 22, \"x\": 333\n}";

struct ExpectedPair {
    range: std::ops::Range<usize>,
    text: &'static str,
    key: std::ops::Range<usize>,
    value: std::ops::Range<usize>,
}

const PAIRS: [ExpectedPair; 3] = [
    ExpectedPair {
        range: 3..10,
        text: r#""é": 1"#,
        key: 3..7,
        value: 9..10,
    },
    ExpectedPair {
        range: 13..25,
        text: r#""東京": 22"#,
        key: 13..21,
        value: 23..25,
    },
    ExpectedPair {
        range: 27..35,
        text: r#""x": 333"#,
        key: 27..30,
        value: 32..35,
    },
];

/// Check each selected tree against the byte map before using either in a
/// query. The grammars agree on key/value edges, even though only upstream
/// gives the two leaf kinds queryable names.
fn parsed_utf8() -> (AdzeDocument, tree_sitter::Language, tree_sitter::Tree) {
    let document = adze_example::json_like::grammar::parse_document(UTF8_SOURCE).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(document.diagnostics().is_empty());
    let entries = adze_entries_in_order(&document);
    assert_eq!(entries.len(), PAIRS.len());
    for (id, expected) in entries.into_iter().zip(&PAIRS) {
        let node = document.tree().node(id).unwrap();
        assert!(node.is_named() && !node.is_extra());
        assert_eq!(node.grammar_name(), Some("Entry"));
        assert_eq!(node.byte_range(), expected.range);
        assert_eq!(
            document.source_slice(node.byte_range()),
            Some(expected.text)
        );
        for (field, range) in [("key", &expected.key), ("value", &expected.value)] {
            let child = node.edge_by_field_name(field).unwrap().child().unwrap();
            assert_eq!(child.field_name(), Some(field));
            assert_eq!(&child.byte_range(), range);
        }
        let extra = node.child(2).unwrap();
        assert!(extra.is_extra());
        assert_eq!(document.source_slice(extra.byte_range()), Some(" "));
    }

    let (language, tree) = upstream_parse(UTF8_SOURCE);
    let pairs = upstream_pairs_in_order(tree.root_node());
    assert_eq!(pairs.len(), PAIRS.len());
    for (pair, expected) in pairs.into_iter().zip(&PAIRS) {
        assert!(pair.is_named() && !pair.is_extra());
        assert_eq!(pair.byte_range(), expected.range);
        assert_eq!(UTF8_SOURCE.get(pair.byte_range()), Some(expected.text));
        for (field, kind, range) in [
            ("key", "string", &expected.key),
            ("value", "number", &expected.value),
        ] {
            let child = pair.child_by_field_name(field).unwrap();
            assert_eq!(child.kind(), kind);
            assert_eq!(&child.byte_range(), range);
        }
    }
    (document, language, tree)
}

#[test]
fn matrix_utf8_whole_entry_predicates_filter_the_same_matches() {
    let (document, language, tree) = parsed_utf8();
    let rows: [(&str, &[usize]); 7] = [
        ("", &[0, 1, 2]),
        (r#"(#eq? @entry "\"é\": 1")"#, &[0]),
        (r#"(#eq? @entry "absent")"#, &[]),
        (r#"(#not-eq? @entry "\"é\": 1")"#, &[1, 2]),
        (r#"(#match? @entry "^.*22$")"#, &[1]),
        (r#"(#not-match? @entry "^.*22$")"#, &[0, 2]),
        (r#"(#any-of? @entry "\"é\": 1" "\"x\": 333")"#, &[0, 2]),
    ];
    for (predicate, selected) in rows {
        let expected: Vec<_> = selected
            .iter()
            .map(|&index| {
                let pair = &PAIRS[index];
                receipt("entry", pair.range.start, pair.range.end, pair.text)
            })
            .collect();
        let adze = adze_captures(&document, &format!("(Entry) @entry {predicate}"));
        let upstream = upstream_captures(
            &language,
            &tree,
            UTF8_SOURCE,
            &format!("((pair) @entry {predicate})"),
        );
        assert_eq!(adze, expected, "Adze {predicate}");
        assert_eq!(upstream, expected, "Tree-sitter {predicate}");
    }
}

#[test]
fn matrix_selected_root_and_byte_range_return_exact_document_local_ids() {
    let (document, language, tree) = parsed_utf8();
    let entries = adze_entries_in_order(&document);
    let pairs = upstream_pairs_in_order(tree.root_node());
    let query = compile_query_for_document("(Entry) @entry", &document).unwrap();
    let matcher = QueryMatcher::new(&query, document.source_text(), &[]);
    let upstream_query = tree_sitter::Query::new(&language, "(pair) @entry").unwrap();
    assert_eq!(query.capture_names(), ["entry"]);
    assert_eq!(upstream_query.capture_names(), ["entry"]);

    // 15..16 is inside a multibyte character. The filter operates on bytes
    // and still returns the complete capture. 11..12 is only a newline.
    for (selected, bytes, root_only, expected) in [
        (None, Some(15..16), false, Some(1usize)),
        (None, Some(11..12), false, None),
        (None, None, true, None),
        (Some(1usize), None, true, Some(1)),
        (Some(1), Some(15..16), false, Some(1)),
        (Some(1), Some(8..9), false, None),
    ] {
        let hits = matcher
            .matches_document_with_options_checked(
                &document,
                selected.map(|i| entries[i]),
                bytes.as_ref(),
                root_only,
            )
            .unwrap();
        let mut cursor = tree_sitter::QueryCursor::new();
        cursor.set_max_start_depth(root_only.then_some(0));
        if let Some(range) = bytes.clone() {
            cursor.set_byte_range(range);
        }
        let root = selected.map_or_else(|| tree.root_node(), |i| pairs[i]);
        let mut upstream = cursor.matches(&upstream_query, root, UTF8_SOURCE.as_bytes());
        let context = format!("root {selected:?}, bytes {bytes:?}, root_only {root_only}");
        if let Some(index) = expected {
            assert_eq!(hits.len(), 1, "Adze {context}");
            let capture = &hits[0].captures;
            assert_eq!(capture.len(), 1);
            assert_eq!((capture[0].index, capture[0].node_id), (0, entries[index]));
            let hit = upstream.next().expect(&context);
            assert_eq!(hit.captures.len(), 1);
            assert_eq!(hit.captures[0].index, 0);
            assert_eq!(hit.captures[0].node, pairs[index]);
        } else {
            assert!(hits.is_empty(), "Adze {context}");
        }
        assert!(upstream.next().is_none(), "Tree-sitter {context}");
    }
}
