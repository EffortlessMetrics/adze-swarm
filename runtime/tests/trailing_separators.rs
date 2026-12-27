//! `#[adze::delimited(..., trailing = true)]` accepts a final separator (#876).

use adze::document::NodeId;
use adze_example::trailing_separators::grammar::{Lists, parse, parse_document};

#[test]
fn a_trailing_separator_is_accepted_and_is_not_an_element() {
    for (source, names, words) in [
        ("[] x", &[][..], &["x"][..]),
        ("[a] x;", &["a"], &["x"]),
        ("[a,] x; y", &["a"], &["x", "y"]),
        ("[a, b] x; y/", &["a", "b"], &["x", "y"]),
        ("[a, b, c , ] x", &["a", "b", "c"], &["x"]),
    ] {
        let document = parse_document(source).expect("document");
        assert!(document.diagnostics().is_empty(), "{source}");
        for lists in [
            parse(source).expect("typed value"),
            document.ast::<Lists>().expect("document value"),
        ] {
            let texts: Vec<_> = lists.names.iter().map(|name| name.text.as_str()).collect();
            assert_eq!(texts, names, "{source}");
            assert_eq!(lists.words, words, "{source}");
        }
        // The document's own field holds the elements and nothing else.
        let tree = document.tree();
        let fields: Vec<_> = (0..tree.node_count())
            .filter_map(|index| tree.node(NodeId::new(index)))
            .filter(|node| node.field_name() == Some("names"))
            .map(|node| node.utf8_text().expect("text"))
            .filter(|text| !text.is_empty())
            .collect();
        assert_eq!(fields, names, "{source}");
    }
}

#[test]
fn only_one_separator_can_follow_the_last_element() {
    for (source, at) in [
        ("[,] x", 1),
        ("[a,,] x", 3),
        ("[a,,b] x", 3),
        ("[,a] x", 1),
        ("[a] x;/", 6),
        ("[a] ;", 4),
    ] {
        let errors = parse(source).expect_err(source);
        assert_eq!(errors[0].byte_span().start, at, "{source}");
    }
}
