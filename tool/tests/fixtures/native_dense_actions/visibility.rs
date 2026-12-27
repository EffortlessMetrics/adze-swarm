//! A hidden field type can keep its nominal schema and still expose
//! the actual selected syntax node in both generated engines.
use super::*;
use adze::__private::{EngineDispatch, engine_dispatch_for_language};
use adze::document::{AdzeDocument, AdzeNode, SyntaxNode};

fn check_schema(doc: &AdzeDocument, many: bool) {
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert!(doc.diagnostics().is_empty());
    doc.validate_fields().unwrap();
    let root = doc.tree().root();
    assert_eq!(root.kind_name(), Some("source_file"));
    assert_eq!(root.grammar_id(), SymbolId(4));
    assert_eq!(root.byte_range(), 0..doc.source_text().len());
    assert_eq!(root.child_count(), if many { 3 } else { 2 });
    doc.validate_fields_strict_at(root.node_id()).unwrap();
    let language = doc.language();
    let hidden = language.symbol(SymbolId(5)).unwrap();
    assert_eq!(hidden.name(), "_wrapped");
    assert!(!hidden.is_visible() && !hidden.is_supertype());
    let supertype = language.symbol(SymbolId(6)).unwrap();
    assert_eq!(supertype.name(), "_value");
    assert!(!supertype.is_visible() && supertype.is_supertype());
    assert_eq!(language.subtypes(SymbolId(6)), [SymbolId(7), SymbolId(8)]);
    let part = language
        .checked_field_semantics(SymbolId(4), "part")
        .unwrap()
        .unwrap();
    assert!(part.required);
    assert_eq!(part.multiple, many);
    assert_eq!(part.target_kinds, [SymbolId(6)]);
}

// Compare with physical child identities, independent of the field projection.
fn concrete(doc: &AdzeDocument, slot: usize, streaming: bool) -> AdzeNode<'_> {
    let mut selected = doc.tree().root().child(slot).unwrap();
    assert_eq!(selected.field_name(), Some("part"));
    if streaming {
        if slot == 0 {
            assert_eq!(selected.grammar_id(), SymbolId(5));
            selected = selected.child(0).unwrap();
        }
        assert_eq!(selected.grammar_id(), SymbolId(6));
        selected = selected.child(0).unwrap();
    }
    assert!(selected.is_visible() && selected.is_named());
    selected
}

#[test]
fn hidden_field_has_concrete_handles() {
    macro_rules! check {
        ($module:ident, $glr:literal) => {{
            let identity = &$module::START_IDENTITY;
            assert_eq!(
                engine_dispatch_for_language(identity.language),
                if $glr {
                    EngineDispatch::StreamingGlr
                } else {
                    EngineDispatch::DeterministicLr
                }
            );
            for (input, kind, id) in [("123!", "number", 7), ("abc!", "name", 8)] {
                let doc = $module::parse_document(input).unwrap();
                check_schema(&doc, false);
                let node = concrete(&doc, 0, $glr);
                assert_eq!(node.kind_name(), Some(kind));
                assert_eq!(node.grammar_id(), SymbolId(id));
                let owner = $module::syntax::source_file(&doc).unwrap();
                let number: Option<$module::syntax::Number<'_>> = owner.part_number();
                let name: Option<$module::syntax::Name<'_>> = owner.part_name();
                assert_eq!((number.is_some(), name.is_some()), (id == 7, id == 8));
                let (selected, text, span) = match (number, name) {
                    (Some(n), None) => (n.node_id(), n.text(), n.byte_range()),
                    (None, Some(n)) => (n.node_id(), n.text(), n.byte_range()),
                    _ => panic!("expected one selected subtype"),
                };
                assert_eq!(selected, node.node_id());
                assert_eq!(text, Some(&input[..3]));
                assert_eq!(span, Some(0..3));
                let direct = adze::__private::parse_with_identity::<Leaves>(
                    input,
                    identity.language,
                    Some(identity),
                )
                .unwrap();
                assert_eq!(direct, Leaves(vec![input[..3].into(), "!".into()]));
                assert_eq!(doc.ast::<Leaves>().unwrap(), direct);
            }
            for (input, span) in [("q!λ", 2..4), ("q!\0", 2..3)] {
                let doc = $module::parse_document(input).unwrap();
                assert_ne!(doc.outcome(), ParseOutcome::Complete);
                assert_eq!(doc.diagnostics()[0].byte_span(), span);
                assert!($module::syntax::source_file(&doc).is_none());
            }
        }};
    }
    check!(dense_super, false);
    check!(paired_super, false);
    #[cfg(feature = "glr")]
    {
        check!(dense_super_glr, true);
        check!(paired_super_glr, true);
    }
}

#[test]
fn repeated_supertypes_preserve_occurrences() {
    macro_rules! check {
        ($module:ident, $glr:literal) => {{
            for (src, positions, names) in [
                ("12!345", vec![0..2, 3..6], vec![]),
                ("ab!3", vec![3..4], vec![0..2]),
                ("1!abc", vec![0..1], vec![2..5]),
            ] {
                let doc = $module::parse_document(src).unwrap();
                check_schema(&doc, true);
                let owner = $module::syntax::source_file(&doc).unwrap();
                let numbers: Vec<$module::syntax::Number<'_>> = owner.part_number();
                let words: Vec<$module::syntax::Name<'_>> = owner.part_name();
                assert_eq!(
                    numbers
                        .iter()
                        .map(|n| n.byte_range().unwrap())
                        .collect::<Vec<_>>(),
                    positions
                );
                assert_eq!(
                    words
                        .iter()
                        .map(|n| n.byte_range().unwrap())
                        .collect::<Vec<_>>(),
                    names
                );
                let view = doc
                    .field_projection_view(owner.node_id(), &["part"])
                    .unwrap();
                assert_eq!(
                    view.nodes("part").map(|n| n.node_id()).collect::<Vec<_>>(),
                    [0, 2].map(|i| concrete(&doc, i, $glr).node_id())
                );
            }
        }};
    }
    check!(dense_super_many, false);
    #[cfg(feature = "glr")]
    check!(paired_super_many, true);
}

#[test]
fn normalized_supertype_fields_preserve_cardinality() {
    macro_rules! check {
        ($opt:ident, $plus:ident, $engine:expr) => {{
            for identity in [&$opt::START_IDENTITY, &$plus::START_IDENTITY] {
                assert_eq!(engine_dispatch_for_language(identity.language), $engine);
            }
            for (src, number, name) in [
                ("!", None, None),
                ("8!", Some("8"), None),
                ("xy!", None, Some("xy")),
            ] {
                let doc = $opt::parse_document(src).unwrap();
                let root = $opt::syntax::source_file(&doc).unwrap();
                assert_eq!(root.part_number().and_then(|n| n.text()), number);
                assert_eq!(root.part_name().and_then(|n| n.text()), name);
            }
            let invalid = $opt::parse_document("8a!").unwrap();
            assert_ne!(invalid.outcome(), ParseOutcome::Complete);
            assert!($opt::syntax::source_file(&invalid).is_none());
            let empty = $plus::parse_document("!").unwrap();
            assert_ne!(empty.outcome(), ParseOutcome::Complete);
            assert!($plus::syntax::source_file(&empty).is_none());
            for (src, spans) in [("a!", vec![0..1]), ("a1ab!", vec![0..1, 2..4])] {
                let doc = $plus::parse_document(src).unwrap();
                let root = $plus::syntax::source_file(&doc).unwrap();
                assert_eq!(
                    root.part_name()
                        .iter()
                        .map(|n| n.byte_range().unwrap())
                        .collect::<Vec<_>>(),
                    spans
                );
                assert_eq!(
                    root.part_number()
                        .iter()
                        .map(|n| n.text().unwrap())
                        .collect::<Vec<_>>(),
                    if src == "a!" { vec![] } else { vec!["1"] }
                );
            }
        }};
    }
    check!(
        dense_super_optional,
        dense_super_plus,
        EngineDispatch::DeterministicLr
    );
    #[cfg(feature = "glr")]
    check!(
        paired_super_optional,
        paired_super_plus,
        EngineDispatch::StreamingGlr
    );
}

#[test]
fn hidden_owner_requires_exact_alternatives() {
    use adze::__private::parse_document_with_descriptor_v2_and_identity;
    for stale in [false, true] {
        let mut descriptor = dense_super::LANGUAGE_DESCRIPTOR_V2;
        let program = descriptor.field_projection.as_mut().unwrap();
        let mut owners = program.owners.to_vec();
        if stale {
            // Widths still agree, but the number alternative cannot also
            // certify the missing name branch.
            let value = owners.iter_mut().find(|o| o.owner == 6).unwrap();
            let first = value.alternatives[0];
            value.alternatives = Box::leak(Box::new([first, first]));
        } else {
            owners.retain(|o| o.owner != 6);
        }
        program.owners = Box::leak(owners.into_boxed_slice());
        let descriptor = Box::leak(Box::new(descriptor));
        let parsed = parse_document_with_descriptor_v2_and_identity(
            "123!",
            descriptor,
            Some(&dense_super::START_IDENTITY),
            "dense_super",
        );
        let doc = parsed.unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        let root = doc.tree().root_id();
        let incomplete = adze::document::FieldProjectionError::Incomplete { node: root };
        assert_eq!(doc.validate_fields_strict_at(root), Err(incomplete.clone()));
        assert_eq!(
            dense_super::syntax::SourceFile::try_cast(&doc, root).unwrap_err(),
            incomplete
        );
    }
}

#[cfg(feature = "query")]
#[test]
fn query_returns_concrete_subtype() {
    use adze::query::{DocumentQueryError, QueryError, compile_query_for_document};
    macro_rules! check {
        ($module:ident, $glr:literal) => {{
            for (src, kind, wrong) in [("123!", "number", "name"), ("abc!", "name", "number")] {
                let doc = $module::parse_document(src).unwrap();
                let selected = concrete(&doc, 0, $glr);
                for (pattern, count) in [("_value", 1), (kind, 1), (wrong, 0)] {
                    let source = format!("(source_file part: ({pattern} @v))");
                    let query = compile_query_for_document(&source, &doc).unwrap();
                    let matches = query.matches_document(&doc).unwrap();
                    assert_eq!(matches.len(), count);
                    for item in matches {
                        assert_eq!(item.captures.len(), 1);
                        assert_eq!(item.captures[0].node_id, selected.node_id());
                    }
                }
                let invalid = compile_query_for_document("(source_file part: (letters @wrong))", &doc);
                assert!(matches!(
                    invalid,
                    Err(DocumentQueryError::Query(QueryError::InvalidChild { owner, child }))
                        if owner == "source_file" && child == "letters"
                ));
            }
        }};
    }
    check!(dense_super, false);
    check!(paired_super, false);
    #[cfg(feature = "glr")]
    {
        check!(dense_super_glr, true);
        check!(paired_super_glr, true);
    }
}
