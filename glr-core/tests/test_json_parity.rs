//! Drive the extracted grammar with real terminal IDs and byte spans.
#![cfg(feature = "json-parity")]

#[path = "support/json_table.rs"]
mod json_table;
use json_table::{load, symbol};

use adze_glr_core::Driver;

#[test]
fn test_json_simple_object() {
    let table = load();
    let tokens = ["{", "}"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| (u32::from(symbol(&table, name).0), i as u32, i as u32 + 1));
    let forest = Driver::new(&table).parse_tokens(tokens).expect("parse {}");
    let view = forest.view();
    let [root] = view.roots() else {
        panic!("expected one document");
    };
    assert_eq!(view.span(*root).start..view.span(*root).end, 0..2);
    let mut id = *root;
    for expected in ["document", "_value", "object"] {
        assert_eq!(view.kind(id), u32::from(symbol(&table, expected).0));
        assert_eq!(view.error_meta(id).cost, 0);
        if expected != "object" {
            let [child] = view.best_children(id) else {
                panic!("expected a single child for {expected}");
            };
            id = *child;
        }
    }
    let children = view.best_children(id);
    assert_eq!(children.len(), 2);
    for (i, name) in ["{", "}"].into_iter().enumerate() {
        let child = children[i];
        assert_eq!(view.kind(child), u32::from(symbol(&table, name).0));
        assert_eq!(
            view.span(child).start..view.span(child).end,
            i as u32..i as u32 + 1
        );
        assert!(!view.error_meta(child).missing);
    }
}
