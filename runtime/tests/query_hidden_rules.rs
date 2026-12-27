//! Queries look through the helper rules that a generated parser adds.
#![cfg(all(feature = "pure-rust", feature = "query"))]

use adze::query::compile_query_for_document;
use adze::query::matcher_v2::DocumentQueryMatch;

/// The generated repetition nests a helper rule for each further element.
#[test]
fn a_list_pattern_sees_every_element() {
    let source = "a | 1, 22, 333 | ";
    let document = adze_example::named_separators::grammar::parse_document(source).unwrap();
    let hits = |pattern: &str| {
        let query = compile_query_for_document(pattern, &document).unwrap();
        let matches = query.matches_document(&document).unwrap();
        let text = |id| source[document.tree().node(id).unwrap().byte_range()].to_owned();
        let join = |m: &DocumentQueryMatch| {
            let texts: Vec<_> = m.captures.iter().map(|c| text(c.node_id)).collect();
            texts.join(" ")
        };
        matches.iter().map(join).collect::<Vec<_>>()
    };
    let list = "Lists_numbers_vec_contents";
    assert_eq!(hits(&format!("({list} (Number) @n)")), ["1", "22", "333"]);
    assert_eq!(hits(&format!("({list} . (Number) @n)")), ["1"]);
    assert_eq!(hits(&format!("({list} (Number) @n .)")), ["333"]);
    assert_eq!(
        hits(&format!("({list} (Comma) @c . (Number) @n)")),
        [", 22", ", 333"]
    );
}
