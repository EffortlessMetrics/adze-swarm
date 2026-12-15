//! Traverse syntax failures independently of the typed extraction budget.
#![cfg(feature = "pure-rust")]

use adze::errors::{ParseError, ParseErrorReason, collect_parsing_errors};
use adze::pure_parser::{ParsedNode, ParsedNodeBuilder};

fn node(children: Vec<ParsedNode>, start: usize, end: usize, error: bool) -> ParsedNode {
    ParsedNodeBuilder::new(1, children, start, end)
        .is_error(error)
        .build()
}

fn missing(at: usize) -> ParsedNode {
    ParsedNodeBuilder::new(999, vec![], at, at)
        .is_missing(true)
        .build()
}

fn unexpected(error: &ParseError, range: (usize, usize), value: &str) {
    assert_eq!((error.start, error.end), range);
    assert!(matches!(&error.reason, ParseErrorReason::UnexpectedToken(token) if token == value));
}

#[test]
fn deep_valid_wrappers_do_not_hide_the_inner_syntax_error() {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let mut root = node(vec![], 1, 4, true);
            for _ in 0..8192 {
                root = node(vec![root], 0, 5, false);
            }
            let mut errors = vec![];
            collect_parsing_errors(&root, "a雪b".as_bytes(), &mut errors);
            assert_eq!(errors.len(), 1);
            unexpected(&errors[0], (1, 4), "雪");
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn deeply_nested_failures_can_be_inspected_and_dropped() {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let mut root = node(vec![], 0, 1, true);
            for _ in 0..16384 {
                root = node(vec![root], 0, 1, true);
            }
            let mut errors = vec![];
            collect_parsing_errors(&root, b"@", &mut errors);
            assert_eq!(errors.len(), 1);
            let mut current = &errors[0];
            let mut levels = 0;
            while let ParseErrorReason::FailedNode(children) = &current.reason {
                assert_eq!(children.len(), 1);
                current = &children[0];
                levels += 1;
            }
            assert_eq!(levels, 32);
            unexpected(current, (0, 1), "@");
            assert!(format!("{errors:?}").contains("UnexpectedToken"));
            drop(errors);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn grouping_preserves_order_empty_groups_and_existing_errors() {
    let input = "xλz";
    let mut errors = vec![];
    collect_parsing_errors(&missing(0), b"", &mut errors);
    let grouped = node(
        vec![
            node(vec![], 0, 1, true),
            missing(1),
            node(vec![], 1, 3, true),
        ],
        0,
        3,
        true,
    );
    let empty = node(vec![node(vec![], 3, 4, false)], 3, 4, true);
    let root = node(vec![grouped, empty, node(vec![], 3, 4, true)], 0, 4, false);
    collect_parsing_errors(&root, input.as_bytes(), &mut errors);
    assert_eq!(errors.len(), 4);
    assert!(matches!(
        errors[0].reason,
        ParseErrorReason::MissingToken(_)
    ));
    assert_eq!((errors[1].start, errors[1].end), (0, 3));
    let ParseErrorReason::FailedNode(inner) = &errors[1].reason else {
        panic!("expected failure group");
    };
    assert_eq!(inner.len(), 3);
    unexpected(&inner[0], (0, 1), "x");
    assert_eq!(inner[1].expected, ["unknown"]);
    assert_eq!((inner[1].start, inner[1].end), (1, 1));
    unexpected(&inner[2], (1, 3), "λ");
    assert!(matches!(&errors[2].reason, ParseErrorReason::FailedNode(inner) if inner.is_empty()));
    unexpected(&errors[3], (3, 4), "z");
}

#[test]
fn missing_descendant_does_not_look_clean() {
    let root = node(vec![node(vec![missing(1)], 0, 1, false)], 0, 1, false);
    let mut errors = vec![];
    collect_parsing_errors(&root, b"a", &mut errors);
    assert!(root.has_error());
    assert_eq!(errors.len(), 1);
    assert!(matches!(
        errors[0].reason,
        ParseErrorReason::MissingToken(_)
    ));
}

#[test]
fn grouping_limit_retains_distinct_leaf_spans_and_sibling_order() {
    let mut root = node(
        vec![
            node(vec![], 1, 2, true),
            missing(2),
            node(vec![], 2, 3, true),
        ],
        1,
        3,
        true,
    );
    for _ in 0..96 {
        root = node(vec![root], 0, 4, true);
    }
    let root = node(
        vec![node(vec![], 0, 1, true), root, node(vec![], 3, 4, true)],
        0,
        4,
        false,
    );
    let mut errors = vec![];
    collect_parsing_errors(&root, b"wxyz", &mut errors);
    assert_eq!(errors.len(), 3);
    unexpected(&errors[0], (0, 1), "w");
    unexpected(&errors[2], (3, 4), "z");
    let mut current = &errors[1];
    for _ in 0..31 {
        let ParseErrorReason::FailedNode(children) = &current.reason else {
            panic!("expected the enclosing error group");
        };
        assert_eq!(children.len(), 1);
        current = &children[0];
    }
    let ParseErrorReason::FailedNode(children) = &current.reason else {
        panic!("expected the innermost group");
    };
    assert_eq!(children.len(), 3);
    unexpected(&children[0], (1, 2), "x");
    assert!(matches!(
        &children[1].reason,
        ParseErrorReason::MissingToken(_)
    ));
    assert_eq!((children[1].start, children[1].end), (2, 2));
    unexpected(&children[2], (2, 3), "y");
}

#[test]
fn empty_invalid_and_out_of_bounds_text_keep_the_failed_node_span() {
    for (start, end) in [(0, 0), (0, 1), (2, 7), (4, 1)] {
        let mut errors = vec![];
        collect_parsing_errors(&node(vec![], start, end, true), &[0xff], &mut errors);
        assert_eq!(errors.len(), 1);
        assert_eq!((errors[0].start, errors[0].end), (start, end));
        assert!(
            matches!(&errors[0].reason, ParseErrorReason::FailedNode(inner) if inner.is_empty())
        );
    }
}
