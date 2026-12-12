//! Document-backed query matcher coverage through public APIs only.

#![cfg(all(test, feature = "pure-rust", feature = "query"))]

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
