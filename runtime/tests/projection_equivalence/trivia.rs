//! One generated document supplies every view. The independent expectations
//! are byte locations in the input and the fields of the annotated grammar.
use super::{assert_json_node_matches_document, assert_same_node, assert_ts_node_matches_document};
use adze::{
    document::{AdzeDocument, AdzeNode, NodeId, ParseOutcome, SyntaxNode},
    query::compile_query_for_document,
    ts_compat::{Language, Point, Tree},
};
use adze_example::fielded_cardinality_contract::grammar::{self, Payload, syntax};
use std::ops::Range;

const MANY: &str = " \t( 11 \n ab ) [ word ] \r\n{ 7 , z,\t7 }\n";
const BAD: &str = " \t( 11 \n ab ) [ word ] \r\n{ 7 , z, 7 λ}\n";

fn projections(document: &AdzeDocument) -> Tree {
    let source = document.source_text();
    let root = document.tree().root();
    assert_eq!(root.kind_name(), Some("source_file"));
    assert_eq!(root.byte_range(), 0..source.len());
    let tree = Tree::from_document(
        Language::from_ts_language(document.language().name(), grammar::language()).into(),
        document,
    );
    assert_ts_node_matches_document(root, tree.root_node(), source.as_bytes());
    assert_json_node_matches_document(root, &document.to_json_value()["tree"]["root"]);

    let mut extras = vec![];
    for index in 0..document.tree().node_count() {
        let node = document.tree().node(NodeId::new(index)).unwrap();
        let range = node.byte_range();
        let points = node.point_range();
        for (offset, point) in [(range.start, points.start), (range.end, points.end)] {
            let prefix = &source[..offset];
            assert_eq!(point.row as usize, prefix.matches('\n').count());
            assert_eq!(
                point.column as usize,
                prefix.rsplit('\n').next().unwrap().len()
            );
        }
        if let Some(parent) = node.parent() {
            let outer = parent.byte_range();
            assert!(outer.start <= range.start && range.end <= outer.end);
        }
        if node.is_extra() {
            assert_eq!(node.child_count(), 0);
            assert_eq!(node.field_name(), None);
            assert!(!node.parent().unwrap().is_terminal());
            extras.push(range);
        }
    }
    let whitespace = source
        .char_indices()
        .filter(|(_, c)| c.is_ascii_whitespace())
        .map(|(i, _)| i..i + 1)
        .collect::<Vec<_>>();
    assert_eq!(extras, whitespace, "{source:?}");
    tree
}

fn captures<'a>(document: &'a AdzeDocument, pattern: &str) -> Vec<AdzeNode<'a>> {
    let query = compile_query_for_document(pattern, document).unwrap();
    let matches = query.matches_document(document).unwrap();
    let [found] = matches.as_slice() else {
        panic!("expected one match for {pattern}")
    };
    found
        .captures
        .iter()
        .map(|c| document.tree().node(c.node_id).unwrap())
        .collect()
}

fn complete(
    source: &str,
    first: Range<usize>,
    second: Option<Range<usize>>,
    expected: &[Range<usize>],
) {
    let doc = grammar::parse_document(source).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert_eq!(doc.validate_fields(), Ok(()));
    projections(&doc);

    let owner = doc.tree().root().child(0).unwrap();
    let typed = syntax::Document::try_cast(&doc, owner.node_id())
        .unwrap()
        .unwrap();
    let query = "(Document . pair: (Pair @part) . content: (Content @part) . list: (List @part) .)";
    let parts = captures(&doc, query);
    assert_eq!(parts.len(), 3);
    let pair = typed.pair().unwrap();
    let list = typed.list().unwrap();
    assert_same_node(pair, parts[0]);
    assert_same_node(typed.content().unwrap(), parts[1]);
    assert_same_node(list, parts[2]);
    for child in &parts {
        assert_eq!(doc.validate_fields_strict_at(child.node_id()), Ok(()));
    }
    assert_eq!(pair.first().unwrap().byte_range(), Some(first));
    assert_eq!(pair.second().map(|n| n.byte_range().unwrap()), second);

    let items = list.item();
    let payload = parts[1].child_by_field_name("value").unwrap();
    assert_eq!(payload.kind_name(), Some("Payload"));
    let fact = doc
        .language()
        .checked_field_semantics(parts[2].grammar_id(), "item")
        .unwrap()
        .unwrap();
    assert!(!fact.required && fact.multiple);
    assert_eq!(fact.target_kinds, [payload.grammar_id()]);
    let item_query = match expected.len() {
        0 => "(List item: (Payload @p)*)",
        1 => "(List . item: (Payload @p)+ .)",
        3 => "(List . item: (Payload @p) . item: (Payload @p) . item: (Payload @p) .)",
        _ => unreachable!(),
    };
    let selected = captures(&doc, item_query);
    assert_eq!(items.len(), expected.len());
    assert_eq!(selected.len(), expected.len());
    for ((item, node), span) in items.into_iter().zip(selected).zip(expected) {
        assert_eq!(node.field_name(), Some("item"));
        assert_eq!(node.parent_id(), Some(list.node_id()));
        assert_eq!(node.grammar_id(), payload.grammar_id());
        assert_eq!(node.byte_range(), *span);
        assert_eq!(node.utf8_text().unwrap(), &source[span.clone()]);
        assert_same_node(item, node);
        let leaf = node.child_by_field_name("value").unwrap();
        assert_eq!(leaf.byte_range(), *span);
        assert_eq!(doc.validate_fields_strict_at(node.node_id()), Ok(()));
    }
    let ast = doc.ast::<grammar::Document>().unwrap();
    assert_eq!(ast, grammar::parse(source).unwrap());
    assert_eq!(ast.pair.first, 11);
    assert_eq!(ast.pair.second.as_deref(), second.map(|_| "ab"));
    let expected_values: Vec<_> = expected
        .iter()
        .map(|span| match &source[span.clone()] {
            "7" => Payload::Number { value: 7 },
            "z" => Payload::Word {
                value: "z".to_string(),
            },
            other => panic!("unexpected payload {other}"),
        })
        .collect();
    assert_eq!(ast.list.items, expected_values);
}

#[test]
fn ordered_fields_across_trivia_match_queries_typed_nodes_and_compat() {
    complete(" ( 11 ) [ 7 ] { \n }\t", 3..5, None, &[]);
    complete(
        " ( 11 ) [ 7 ] { 7\n }\t",
        3..5,
        None,
        std::slice::from_ref(&(16..17)),
    );
    complete(MANY, 4..6, Some(9..11), &[27..28, 31..32, 34..35]);
}

#[test]
fn recovered_list_refuses_typed_fields_and_retains_the_multibyte_error() {
    let doc = grammar::parse_document(BAD).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Recovered);
    let tree = projections(&doc);
    let [diagnostic] = doc.diagnostics() else {
        panic!("expected one recovery")
    };
    assert_eq!(diagnostic.byte_span(), 36..38);
    assert_eq!(diagnostic.found.as_deref(), Some("λ"));
    assert_eq!(diagnostic.expected, [",", "}"]);
    let [id] = diagnostic.related_nodes.as_slice() else {
        panic!("expected one flagged node")
    };
    let error = doc.tree().node(*id).unwrap();
    assert!(error.is_error() && !error.is_missing());
    assert_eq!(error.byte_range(), 36..38);
    let root = tree.root_node();
    for node in [
        root.descendant_for_byte_range(36, 38).unwrap(),
        root.descendant_for_point_range(Point { row: 2, column: 11 }, Point { row: 2, column: 13 })
            .unwrap(),
    ] {
        assert!(node.is_error());
        assert_eq!(node.byte_range(), 36..38);
    }
    let parts = captures(&doc, "(Document pair: (Pair @part) list: (List @part))");
    assert_eq!(
        parts
            .iter()
            .map(|node| node.byte_range())
            .collect::<Vec<_>>(),
        [2..13, 25..39]
    );
    assert!(syntax::List::try_cast(&doc, parts[1].node_id()).is_err());
    for result in [
        grammar::parse(BAD).map(|_| ()),
        doc.ast::<grammar::Document>().map(|_| ()),
        doc.ast_from_node::<grammar::Document>(doc.tree().root_id())
            .map(|_| ()),
    ] {
        let errors = result.unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 36..38);
    }
    complete(MANY, 4..6, Some(9..11), &[27..28, 31..32, 34..35]);
}
