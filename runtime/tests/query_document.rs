//! Document-backed query matcher coverage through public APIs only.

#![cfg(all(test, feature = "pure-rust", feature = "query"))]

use adze::document::NodeId;
use adze::query::matcher_v2::{DocumentQueryMatch, QueryMatcher};
use adze_ir::Grammar;

fn query_grammar_for(document: &adze::document::AdzeDocument) -> Grammar {
    let mut grammar = Grammar::new("parser-produced-query".to_string());
    for symbol in document.language().symbols() {
        // find_symbol resolves through rule keys + rule_names; empty rule
        // bodies suffice since matching never lowers this grammar.
        grammar
            .rule_names
            .insert(symbol.symbol_id(), symbol.name().to_string());
        grammar.rules.entry(symbol.symbol_id()).or_default();
    }
    grammar
}

fn captured_texts<'a>(
    document: &'a adze::document::AdzeDocument,
    source: &'a str,
    m: &DocumentQueryMatch,
) -> Vec<&'a str> {
    m.captures
        .iter()
        .map(|capture| {
            let node = document
                .tree()
                .node(capture.node_id)
                .expect("captured id resolves");
            &source[node.byte_range()]
        })
        .collect()
}

#[test]
fn test_matches_document_on_parser_produced_document() {
    // Real lexer and tables: the arithmetic grammar parses "1+2" into
    // (Expr_Add left:(Expr) operator:(+) right:(Expr)); both sides share
    // one capture name. Query identifiers resolve through the document's
    // own language facts.
    let source = "1+2";
    let document =
        adze_example::fielded_precedence_typed_cst_contract::grammar::parse_document(source)
            .expect("real parse succeeds");
    let grammar = query_grammar_for(&document);
    let query = adze::query::compile_query("(Expr_Add (Expr @side) (Expr @side))", &grammar)
        .expect("query over real language facts");

    let matcher = QueryMatcher::new(&query, source, &[]);
    let matches = matcher.matches_document(&document);

    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].captures.len(), 2);
    assert!(matches[0].captures.iter().all(|c| c.index == 0));
    assert_eq!(
        captured_texts(&document, source, &matches[0]),
        vec!["1", "2"]
    );
}

#[test]
fn test_field_captures_and_leaf_order_with_interleaved_extras() {
    use adze::document::ParseOutcome;
    use adze_example::fielded_precedence_typed_cst_contract::grammar as fielded;

    let source = " \n17 + 17\n ";
    let document = fielded::parse_document(source).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(document.diagnostics().is_empty());
    let query = adze::query::compile_query(
        "(Expr_Add left: (Expr @side) right: (Expr @side))",
        &query_grammar_for(&document),
    )
    .unwrap();
    let matches = QueryMatcher::new(&query, source, &[]).matches_document(&document);
    assert_eq!(matches.len(), 1);
    let captures = &matches[0].captures;
    assert_eq!(captures.len(), 2);

    let mut leaves = Vec::new();
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        if node.child_count() == 0 {
            leaves.push((node.byte_range(), node.is_extra()));
        }
        for index in (0..node.child_count()).rev() {
            pending.push(node.child(index).unwrap());
        }
    }
    assert_eq!(
        leaves,
        [
            (0..1, true),
            (1..2, true),
            (2..4, false),
            (4..5, true),
            (5..6, false),
            (6..7, true),
            (7..9, false),
            (9..10, true),
            (10..11, true),
        ]
    );
    for (field, capture) in ["left", "right"].into_iter().zip(captures) {
        let side = document.tree().node(capture.node_id).unwrap();
        assert_eq!(side.field_name(), Some(field));
        assert_eq!(capture.index, 0);
    }

    #[cfg(feature = "ts-compat")]
    {
        use adze::ts_compat::{Language, Point, Tree};
        let language = Language::from_ts_language("fielded", fielded::language());
        let tree = Tree::from_document(std::sync::Arc::new(language), &document);
        let root = tree.root_node();
        assert_eq!(root.byte_range(), 0..source.len());
        for ((field, span, column), capture) in [("left", 2..4, 0), ("right", 7..9, 5)]
            .into_iter()
            .zip(captures)
        {
            let side = document.tree().node(capture.node_id).unwrap();
            let token = root
                .descendant_for_byte_range(span.start, span.end)
                .unwrap();
            assert_eq!(token.grammar_name(), r"/\d+/");
            assert_eq!(token.byte_range(), span);
            assert_eq!(token.child_count(), 0);
            assert!(!token.is_extra());
            let projected_side = std::iter::successors(token.parent(), |node| node.parent())
                .find(|n| n.field_name() == Some(field))
                .unwrap();
            assert_eq!(projected_side.byte_range(), side.byte_range());
            let start = Point { row: 1, column };
            let end = Point {
                row: 1,
                column: column + 2,
            };
            let by_point = root.descendant_for_point_range(start, end).unwrap();
            assert_eq!(by_point.byte_range(), span);
            assert_eq!(by_point.grammar_name(), token.grammar_name());
        }

        for (span, is_extra) in leaves {
            if !is_extra {
                continue;
            }
            let extra = root
                .descendant_for_byte_range(span.start, span.end)
                .unwrap();
            assert!(extra.is_extra());
            assert_eq!(extra.byte_range(), span);
            assert_eq!(extra.child_count(), 0);
            assert_eq!(extra.field_name(), None);
        }
    }
}

fn document_and_expr_query(source: &str) -> (adze::document::AdzeDocument, adze::query::Query) {
    let document =
        adze_example::fielded_precedence_typed_cst_contract::grammar::parse_document(source)
            .expect("real parse succeeds");
    let query = adze::query::compile_query("(Expr @side)", &query_grammar_for(&document))
        .expect("query over real language facts");
    (document, query)
}

fn match_facts<'a>(
    document: &'a adze::document::AdzeDocument,
    source: &'a str,
    matches: &[DocumentQueryMatch],
) -> Vec<Vec<&'a str>> {
    matches
        .iter()
        .map(|m| captured_texts(document, source, m))
        .collect()
}

fn node_id_for_range(
    document: &adze::document::AdzeDocument,
    range: std::ops::Range<usize>,
) -> NodeId {
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        if node.byte_range() == range {
            return node.node_id();
        }
        for index in (0..node.child_count()).rev() {
            pending.push(node.child(index).expect("child index in range"));
        }
    }
    panic!("node with range {range:?} exists");
}

fn summary(matches: &[DocumentQueryMatch]) -> Vec<(usize, Vec<(u32, NodeId)>)> {
    matches
        .iter()
        .map(|m| {
            (
                m.pattern_index,
                m.captures.iter().map(|c| (c.index, c.node_id)).collect(),
            )
        })
        .collect()
}

#[test]
fn test_matches_document_with_options_default_matches_document() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    assert_eq!(
        summary(&matcher.matches_document_with_options(&document, None, None, false)),
        summary(&matcher.matches_document(&document))
    );
    assert_eq!(
        match_facts(&document, source, &matcher.matches_document(&document)),
        vec![vec!["1+2"], vec!["1"], vec!["2"]]
    );
}

#[test]
fn test_matches_document_with_options_selected_root_scopes_matches() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    let left = node_id_for_range(&document, 0..1);
    let right = node_id_for_range(&document, 2..3);
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, Some(left), None, false)
        ),
        vec![vec!["1"]]
    );
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, Some(right), None, false)
        ),
        vec![vec!["2"]]
    );
}

#[test]
fn test_document_range_requires_a_shared_byte() {
    let source = "10+21";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    let facts = |range| {
        let hits = matcher.matches_document_with_options(&document, None, Some(&range), false);
        match_facts(&document, source, &hits)
    };
    assert_eq!(facts(2..3), [vec!["10+21"]]);
    assert_eq!(facts(2..4), [vec!["10+21"], vec!["21"]]);
    assert!(facts(1..1).is_empty());
    assert!(facts(5..6).is_empty());
}

#[test]
fn test_document_query_walks_a_long_repetition_in_source_order() {
    // Each additional entry can nest another generated repeat helper.
    let entry = r#""k":1"#;
    let count = 4096;
    let source = format!("{{{}}}", vec![entry; count].join(","));
    let document = adze_example::json_like::grammar::parse_document(&source).unwrap();
    assert_eq!(document.outcome(), adze::document::ParseOutcome::Complete);
    let query =
        adze::query::compile_query("(Entry @entry)", &query_grammar_for(&document)).unwrap();
    let matcher = QueryMatcher::new(&query, &source, &[]);
    let hits = matcher.matches_document(&document);
    assert_eq!(hits.len(), count);
    for (i, hit) in hits.iter().enumerate() {
        let [capture] = hit.captures.as_slice() else {
            panic!("each entry has exactly one capture")
        };
        let node = document.tree().node(capture.node_id).unwrap();
        let start = 1 + i * (entry.len() + 1);
        assert_eq!(node.byte_range(), start..start + entry.len());
        assert_eq!(&source[node.byte_range()], entry);
    }
}

#[test]
fn test_matches_document_with_options_byte_range_overlap_and_disjoint() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, None, Some(&(0..1)), false)
        ),
        vec![vec!["1+2"], vec!["1"]]
    );
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, None, Some(&(2..3)), false)
        ),
        vec![vec!["1+2"], vec!["2"]]
    );
    assert!(
        matcher
            .matches_document_with_options(&document, None, Some(&(10..20)), false)
            .is_empty(),
        "byte range disjoint from the whole document returns no matches"
    );
    let left = node_id_for_range(&document, 0..1);
    assert!(
        matcher
            .matches_document_with_options(&document, Some(left), Some(&(2..3)), false)
            .is_empty(),
        "byte range disjoint from the selected root returns no matches"
    );
}

#[test]
fn test_matches_document_with_options_root_only_stops_descent() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    assert!(
        matcher
            .matches_document_with_options(&document, None, None, true)
            .is_empty(),
        "root_only must not descend from the non-matching document root"
    );
    let left = node_id_for_range(&document, 0..1);
    assert_eq!(
        match_facts(
            &document,
            source,
            &matcher.matches_document_with_options(&document, Some(left), None, true)
        ),
        vec![vec!["1"]]
    );
}

#[test]
fn test_matches_document_with_options_invalid_root_returns_empty() {
    let source = "1+2";
    let (document, query) = document_and_expr_query(source);
    let matcher = QueryMatcher::new(&query, source, &[]);
    let invalid = NodeId::new(document.tree().node_count());
    assert!(
        matcher
            .matches_document_with_options(&document, Some(invalid), None, false)
            .is_empty()
    );
    assert!(
        matcher
            .matches_document_with_options(&document, Some(NodeId::new(usize::MAX)), None, false)
            .is_empty()
    );
}
