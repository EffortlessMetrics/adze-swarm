//! The bound prefix and its aliased tail share the same underlying rule.
use super::{dense_bound, paired_bound};
use adze_ir::SymbolId;

#[test]
fn test_generated_sequence_field_targets_and_accessors() {
    use adze::document::SyntaxNode;
    macro_rules! check {
        ($module:ident) => {{
            let doc = $module::parse_document("abc").unwrap();
            doc.validate_fields().unwrap();
            for (name, multiple, targets) in [
                ("pair", true, vec![SymbolId(2), SymbolId(3)]),
                ("chosen", false, vec![SymbolId(4)]),
            ] {
                let facts = doc
                    .language()
                    .checked_field_semantics(SymbolId(70), name)
                    .unwrap()
                    .unwrap();
                assert!(facts.required);
                assert_eq!(facts.multiple, multiple);
                assert_eq!(facts.target_kinds, targets);
            }
            let root = doc.tree().root();
            let source = $module::syntax::source_file(&doc).unwrap();
            let a: Vec<$module::syntax::AToken<'_>> = source.pair_a();
            let b: Vec<$module::syntax::BToken<'_>> = source.pair_b();
            let c: Option<$module::syntax::TailToken<'_>> = source.chosen();
            assert_eq!(a.len(), 1);
            assert_eq!(b.len(), 1);
            assert_eq!(
                [a[0].node_id(), b[0].node_id(), c.unwrap().node_id()],
                [0, 1, 2].map(|i| root.child(i).unwrap().node_id())
            );
        }};
    }
    check!(dense_bound);
    check!(paired_bound);
}

#[cfg(feature = "query")]
#[test]
fn test_checked_query_preserves_bound_sequence_targets() {
    use adze::query::{DocumentQueryError, QueryError, compile_query_for_document};

    for doc in [
        dense_bound::parse_document("abc").unwrap(),
        paired_bound::parse_document("abc").unwrap(),
    ] {
        let root = doc.tree().root();
        let query =
            compile_query_for_document("(source_file pair: (a @first) pair: (b @second))", &doc)
                .unwrap();
        let matches = query.matches_document(&doc).unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(
            matches[0]
                .captures
                .iter()
                .map(|c| (c.index, c.node_id))
                .collect::<Vec<_>>(),
            [
                (0, root.child(0).unwrap().node_id()),
                (1, root.child(1).unwrap().node_id())
            ]
        );
        assert!(matches!(
            compile_query_for_document("(source_file chosen: (a @wrong))", &doc),
            Err(DocumentQueryError::Query(QueryError::InvalidChild { owner, child }))
                if owner == "source_file" && child == "a"
        ));
    }
}
