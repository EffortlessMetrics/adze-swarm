//! #863: a valid document passes its own field and child checks, also where
//! the parser keeps the helper of an optional part as a node.
#![cfg(feature = "pure-rust")]

use adze::document::{AdzeDocument, NodeId, ParseOutcome};
use adze_example::dynamic_precedence::leaves;
use adze_example::edit_boundaries::{empty_or_tight, optional_sign};

/// Check the document and return whether a node without a name of its own
/// holds a field.
fn check(source: &str, document: &AdzeDocument) -> bool {
    assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
    assert_eq!(document.validate_fields(), Ok(()), "{source:?}");
    assert_eq!(document.validate_children(), Ok(()), "{source:?}");
    let tree = document.tree();
    (0..tree.node_count())
        .filter_map(|index| tree.node(NodeId::new(index)))
        .any(|node| {
            node.kind().is_some_and(|kind| !kind.is_visible())
                && node.child_edges().any(|edge| edge.field_id().is_some())
        })
}

#[test]
fn valid_documents_pass_their_own_schema_checks() {
    let mut held = false;
    for source in ["x:1", "x:1."] {
        let document = leaves::parse_document(source).expect("document");
        held |= check(source, &document);
    }
    for source in ["do", "a", "-a", "-do"] {
        let document = optional_sign::parse_document(source).expect("document");
        held |= check(source, &document);
    }
    for source in ["b", "ab!", "_b", "_ab"] {
        let document = empty_or_tight::parse_document(source).expect("document");
        held |= check(source, &document);
    }
    // The other parser leaves such nodes out.
    assert_eq!(held, cfg!(feature = "glr"));
}
