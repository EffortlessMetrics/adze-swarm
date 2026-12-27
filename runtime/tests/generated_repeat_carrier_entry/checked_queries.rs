//! Logical fields select existing document IDs. Traversal still sees the
//! physical grammar and every generated helper.
use super::{AdzeDocument, NodeId, ParseOutcome, SyntaxNode, kind_id, physical, split};
use adze::query::{compile_query_for_document, matcher_v2::QueryMatcher};

fn runs(document: &AdzeDocument, pattern: &str) -> Vec<Vec<NodeId>> {
    let query = compile_query_for_document(pattern, document).unwrap();
    query
        .matches_document(document)
        .unwrap()
        .into_iter()
        .map(|m| m.captures.into_iter().map(|c| c.node_id).collect())
        .collect()
}

#[test]
fn checked_repeat_and_optional_fields_capture_the_existing_typed_targets() {
    for source in ["[aaaa!?]", "[]", "[!?]", "[a]", "[a!?]", "[abc!?]", "[abc]"] {
        let doc = split::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        let items = physical(&doc, kind_id(&doc, "letter"));
        let notes = physical(&doc, kind_id(&doc, "note"));
        let typed = split::syntax::source_file(&doc).unwrap();
        let target_count = source.bytes().filter(u8::is_ascii_lowercase).count();
        assert_eq!(items.len(), target_count);
        assert_eq!(notes.len(), usize::from(source.contains("!?")));
        assert_eq!(
            typed
                .items()
                .into_iter()
                .map(|n| n.node_id())
                .collect::<Vec<_>>(),
            items
        );
        assert_eq!(typed.note().map(|n| n.node_id()), notes.first().copied());
        for (i, id) in items.iter().enumerate() {
            let item = doc.tree().node(*id).unwrap();
            assert_eq!(item.byte_range(), i + 1..i + 2);
            assert_ne!(item.parent_id(), Some(doc.tree().root().node_id()));
        }
        if let Some(note) = notes.first() {
            assert_eq!(
                doc.tree().node(*note).unwrap().byte_range(),
                1 + target_count..3 + target_count
            );
        }
        let plus = runs(&doc, "(source_file items: (letter @x)+)");
        if items.is_empty() {
            assert!(plus.is_empty());
        } else {
            assert_eq!(plus, std::slice::from_ref(&items), "{source}");
        }
        assert_eq!(
            runs(&doc, "(source_file items: (letter @x)*)"),
            std::slice::from_ref(&items),
            "{source}"
        );
        assert_eq!(
            runs(&doc, "(source_file note: (note @x)?)"),
            std::slice::from_ref(&notes),
            "{source}"
        );
        let expected: Vec<_> = items.iter().chain(notes.iter()).copied().collect();
        assert_eq!(
            runs(
                &doc,
                r#"(source_file . "[" . items: (letter @x)* . note: (note @x)? . "]" .)"#
            ),
            [expected],
            "{source}"
        );
        assert_eq!(
            runs(&doc, "(letter @x)"),
            items.iter().map(|i| vec![*i]).collect::<Vec<_>>()
        );
        assert!(runs(&doc, "(source_file (letter @x)+)").is_empty());
    }
}

#[test]
fn checked_carrier_field_matches_obey_requested_root_and_capture_ranges() {
    let doc = split::parse_document("[abc!?]").unwrap();
    let items = physical(&doc, kind_id(&doc, "letter"));
    let root = doc.tree().root().node_id();
    let owner = doc.tree().node(items[0]).unwrap().parent_id().unwrap();
    assert_ne!(owner, root);
    let query = compile_query_for_document("(source_file items: (letter @x)+)", &doc).unwrap();
    let matcher = QueryMatcher::new(&query, "foreign source", &[]);
    for (id, range, expected) in [
        (root, 1..2, 1),
        (root, 3..4, 1),
        (root, 0..1, 0),
        (root, 4..6, 0),
        (root, 2..2, 0),
        (owner, 1..2, 0),
        (items[0], 1..2, 0),
    ] {
        let found = matcher
            .matches_document_with_options_checked(&doc, Some(id), Some(&range), true)
            .unwrap();
        assert_eq!(found.len(), expected, "{id:?} {range:?}");
        if let Some(m) = found.first() {
            assert_eq!(
                m.captures.iter().map(|c| c.node_id).collect::<Vec<_>>(),
                items
            );
        }
    }
    assert!(compile_query_for_document("(source_file note: (letter @x))", &doc).is_err());
    assert!(compile_query_for_document("(source_file items: (note @x))", &doc).is_err());
}

#[test]
fn checked_constraints_expand_only_the_fields_the_parent_requests() {
    let doc = split::parse_document("[abc!?]").unwrap();
    let items = physical(&doc, kind_id(&doc, "letter"));
    let query = compile_query_for_document("(source_file items: (letter @x)+)", &doc).unwrap();
    let matcher = QueryMatcher::new(&query, "", &[]);
    assert!(matcher.matches_document(&doc).is_empty());
    assert_eq!(
        matcher.matches_document_checked(&doc).unwrap()[0]
            .captures
            .iter()
            .map(|c| c.node_id)
            .collect::<Vec<_>>(),
        items
    );
    // Requesting the note does not make an unfielded letter pattern
    // traverse an unrelated repetition helper, or vice versa.
    for pattern in [
        "(source_file (letter @x)+ note: (note @n))",
        "(source_file items: (letter @x)+ (note @n))",
    ] {
        assert!(runs(&doc, pattern).is_empty(), "{pattern}");
    }
    assert!(matcher.matches_document(&doc).is_empty());
}

#[test]
fn incomplete_selection_does_not_infer_occurrences_from_surviving_descendants() {
    for (source, outcome) in [
        ("[ab?c]", ParseOutcome::Recovered),
        ("[abc", ParseOutcome::Failed),
    ] {
        let doc = split::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), outcome);
        let root = doc.tree().root().node_id();
        assert!(matches!(
            doc.validate_fields_strict_at(root),
            Err(adze::document::FieldProjectionError::Incomplete { node }) if node == root
        ));
        if outcome == ParseOutcome::Recovered {
            assert!(!runs(&doc, "(letter @x)").is_empty());
        }
        assert!(runs(&doc, "(source_file items: (letter @x)+)").is_empty());
        assert!(runs(&doc, "(source_file note: (note @n))").is_empty());
        assert!(runs(&doc, "(source_file items: (letter @x)*)").is_empty());
        assert!(runs(&doc, "(source_file note: (note @n)?)").is_empty());
    }
}
