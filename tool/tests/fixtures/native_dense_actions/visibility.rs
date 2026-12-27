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
fn hoisted_binding_keeps_the_inner_slot() {
    macro_rules! check {
        ($module:ident, $stream:literal) => {{
            for (input, kind) in [("123!", "number"), ("abc!", "name")] {
                let doc = $module::parse_document(input).unwrap();
                let wrapper = doc.tree().root().child(0).unwrap();
                assert_eq!(wrapper.kind_name(), Some("_wrapped"));
                assert_eq!(wrapper.field_name(), None);
                assert_eq!(wrapper.child_count(), 2);
                let part = wrapper.child(0).unwrap();
                assert_eq!(part.field_name(), Some("part"));
                let node = if $stream {
                    assert_eq!(part.kind_name(), Some("_value"));
                    part.child(0).unwrap()
                } else {
                    part
                };
                assert_eq!(node.kind_name(), Some(kind));
                assert_eq!(node.byte_range(), 0..3);
                let owner = $module::syntax::source_file(&doc).unwrap();
                let selected = match (owner.part_number(), owner.part_name()) {
                    (Some(n), None) => n.node_id(),
                    (None, Some(n)) => n.node_id(),
                    _ => panic!("one concrete child"),
                };
                assert_eq!(selected, node.node_id());
            }
        }};
    }
    check!(dense_hoisted, false);
    #[cfg(feature = "glr")]
    check!(paired_hoisted, true);
}

#[test]
fn external_subtype_keeps_ordinary_sibling_handles() {
    // The input selects a number. It does not require a scanner.
    let doc = scanner_super::parse_document("123!").unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    let root = scanner_super::syntax::source_file(&doc).unwrap();
    let external: Option<scanner_super::syntax::INDENTToken<'_>> = root.part_indent();
    assert!(external.is_none());
    let number = root.part_number().unwrap();
    assert_eq!(number.text(), Some("123"));
    assert_eq!(number.byte_range(), Some(0..3));
}

#[test]
fn compound_declaration_keeps_its_nominal_edge_and_sibling() {
    macro_rules! check {
        ($module:ident, $engine:expr, $nested:literal, $literal:literal) => {{
            assert_eq!(
                engine_dispatch_for_language($module::START_IDENTITY.language),
                $engine
            );
            for (input, pos) in [("1a!", 2), ("!", 0)] {
                let doc = $module::parse_document(input).unwrap();
                assert_eq!(doc.outcome(), ParseOutcome::Complete);
                let root = doc.tree().root();
                if $nested && pos > 0 && $engine == EngineDispatch::DeterministicLr {
                    // LR elides _value here. No nominal node survives and
                    // the compound _inner is not a concrete subtype.
                    assert_eq!(root.child(0).unwrap().kind_name(), Some("_inner"));
                    assert_eq!(
                        doc.validate_fields_strict_at(root.node_id()),
                        Err(adze::document::FieldProjectionError::Incomplete {
                            node: root.node_id()
                        })
                    );
                    assert!($module::syntax::source_file(&doc).is_none());
                    continue;
                }
                doc.validate_fields_strict_at(root.node_id()).unwrap();
                let owner = $module::syntax::source_file(&doc).unwrap();
                let tail = owner.tail().unwrap();
                assert_eq!(tail.text(), Some("!"));
                assert_eq!(tail.byte_range(), Some(pos..pos + 1));
                let view = doc
                    .field_projection_view(owner.node_id(), &["part", "tail"])
                    .unwrap();
                assert_eq!(view.nodes("tail").next().unwrap().node_id(), tail.node_id());
                let mut projected = view.nodes("part");
                if pos > 0 {
                    let part = root.child(0).unwrap();
                    assert_eq!(part.kind_name(), Some("_value"));
                    assert_eq!(part.field_name(), Some("part"));
                    assert_eq!(part.byte_range(), 0..pos);
                    let body = if $nested {
                        assert_eq!(part.child_count(), 1);
                        let helper = part.child(0).unwrap();
                        assert_eq!(helper.kind_name(), Some("_inner"));
                        helper
                    } else {
                        part
                    };
                    assert_eq!(body.child_count(), 2);
                    assert_eq!(
                        body.child(0).unwrap().kind_name(),
                        Some(if $literal { "digits" } else { "number" })
                    );
                    let second = body.child(1).unwrap();
                    let leaf = if stringify!($module).ends_with("_optional_pair") {
                        assert_eq!(second.child_count(), 1);
                        assert_eq!(second.byte_range(), 1..2);
                        second.child(0).unwrap()
                    } else {
                        second
                    };
                    assert_eq!(
                        leaf.kind_name(),
                        Some(if $literal { "letters" } else { "name" })
                    );
                    assert_eq!(projected.next().unwrap().node_id(), part.node_id());
                }
                assert!(projected.next().is_none());
            }
        }};
    }
    check!(
        dense_compound,
        EngineDispatch::DeterministicLr,
        false,
        false
    );
    check!(dense_nested, EngineDispatch::DeterministicLr, true, false);
    check!(
        dense_optional_pair,
        EngineDispatch::DeterministicLr,
        true,
        false
    );
    check!(dense_anonymous, EngineDispatch::DeterministicLr, true, true);
    #[cfg(feature = "glr")]
    {
        check!(paired_compound, EngineDispatch::StreamingGlr, false, false);
        check!(paired_nested, EngineDispatch::StreamingGlr, true, false);
        check!(
            paired_optional_pair,
            EngineDispatch::StreamingGlr,
            true,
            false
        );
        check!(paired_anonymous, EngineDispatch::StreamingGlr, true, true);
    }
}

#[cfg(not(feature = "glr"))]
#[test]
fn direct_tag_selects_the_ordinary_alternative() {
    macro_rules! check {
        ($module:ident) => {{
            assert_eq!(
                engine_dispatch_for_language($module::START_IDENTITY.language),
                EngineDispatch::DeterministicLr
            );
            let doc = $module::parse_document("123!").unwrap();
            let root = doc.tree().root();
            let selected = root.child(0).unwrap();
            assert_eq!(selected.kind_name(), Some("number"));
            assert_eq!(selected.field_name(), Some("special"));
            let owner = $module::syntax::source_file(&doc).unwrap();
            assert_eq!(owner.special().unwrap().node_id(), selected.node_id());
            assert!(owner.part_number().is_none() && owner.part_name().is_none());
            let doc = $module::parse_document("abc!").unwrap();
            let selected = doc.tree().root().child(0).unwrap();
            assert_eq!(selected.field_name(), Some("part"));
            let owner = $module::syntax::source_file(&doc).unwrap();
            assert!(owner.special().is_none() && owner.part_number().is_none());
            assert_eq!(owner.part_name().unwrap().node_id(), selected.node_id());
        }};
    }
    check!(overlap);
    check!(wrapped_overlap);
}

#[test]
fn normalized_alternatives_keep_nominal_fields_and_siblings() {
    macro_rules! check {
        ($module:ident,$engine:expr,$inputs:expr) => {{
            assert_eq!(
                engine_dispatch_for_language($module::START_IDENTITY.language),
                $engine
            );
            for input in $inputs {
                let doc = $module::parse_document(input).unwrap();
                assert_eq!(doc.outcome(), ParseOutcome::Complete);
                let owner = $module::syntax::source_file(&doc).unwrap();
                let tail = owner.tail().unwrap();
                assert_eq!(tail.text(), Some("!"));
                assert_eq!(tail.byte_range(), Some(input.len() - 1..input.len()));
                let view = doc
                    .field_projection_view(owner.node_id(), &["part", "tail"])
                    .unwrap();
                let selected: Vec<_> = view.nodes("part").map(|n| n.node_id()).collect();
                if input == "!" {
                    assert!(selected.is_empty());
                } else {
                    let part = doc.tree().root().child(1).unwrap();
                    assert_eq!(part.kind_name(), Some("_value"));
                    assert_eq!(selected, [part.node_id()]);
                }
            }
        }};
    }
    check!(
        dense_optional_direct,
        EngineDispatch::DeterministicLr,
        ["!"]
    );
    #[cfg(feature = "glr")]
    check!(
        paired_optional_direct,
        EngineDispatch::StreamingGlr,
        ["(1!", "(a!", "(!", "!"]
    );
    check!(dense_plus_direct, EngineDispatch::DeterministicLr, ["!"]);
    #[cfg(feature = "glr")]
    check!(
        paired_plus_direct,
        EngineDispatch::StreamingGlr,
        ["(1!", "(a!", "!"]
    );
    check!(dense_star_direct, EngineDispatch::DeterministicLr, ["!"]);
    #[cfg(feature = "glr")]
    check!(
        paired_star_direct,
        EngineDispatch::StreamingGlr,
        ["(1!", "(a!", "(!", "!"]
    );
    check!(dense_choice_direct, EngineDispatch::DeterministicLr, ["!"]);
    #[cfg(feature = "glr")]
    check!(
        paired_choice_direct,
        EngineDispatch::StreamingGlr,
        ["(1!", "(a!", "(?!", "!"]
    );
    check!(
        dense_sequence_direct,
        EngineDispatch::DeterministicLr,
        ["!"]
    );
    #[cfg(feature = "glr")]
    check!(
        paired_sequence_direct,
        EngineDispatch::StreamingGlr,
        ["(1!", "(a?!", "!"]
    );
}

#[test]
fn stale_subtype_facts_and_alternatives_do_not_select_nominal_fields() {
    use adze::__private::parse_document_with_descriptor_v2_and_identity;
    macro_rules! check {
        ($module:ident, $engine:expr) => {{
            assert_eq!(
                engine_dispatch_for_language($module::START_IDENTITY.language),
                $engine
            );
            // Change one independent input at a time. A wrapper pointing
            // back to the owner, an unrelated helper that loses the name
            // arm, and an unrelated helper with the same visible leaf each
            // have the correct width.
            let clean = $module::parse_document("123!").unwrap();
            let item = $module::syntax::source_file(&clean)
                .unwrap()
                .item()
                .unwrap();
            assert_eq!(item.part_number().unwrap().text(), Some("123"));
            assert!(item.part_name().is_none());
            for (input, change_targets, replacement) in [
                ("123!", true, 5u16),
                ("123!", false, 5),
                ("123!", false, 9),
                ("abc!", false, 10),
                ("123!", false, 10),
            ] {
                let mut descriptor = $module::LANGUAGE_DESCRIPTOR_V2;
                if change_targets {
                    let mut facts = descriptor.field_schema.subtypes.to_vec();
                    let fact = facts.iter_mut().find(|f| f.supertype == 6).unwrap();
                    assert_eq!(fact.targets, [7, 8]);
                    fact.targets = &[7, 5];
                    descriptor.field_schema.subtypes = Box::leak(facts.into_boxed_slice());
                } else {
                    let program = descriptor.field_projection.as_mut().unwrap();
                    let mut owners = program.owners.to_vec();
                    let owner = owners.iter_mut().find(|o| o.owner == 6).unwrap();
                    let mut rules = owner.alternatives.to_vec();
                    assert_eq!(rules[1].rhs, [8]);
                    rules[1].rhs = Box::leak(Box::new([replacement]));
                    owner.alternatives = Box::leak(rules.into_boxed_slice());
                    program.owners = Box::leak(owners.into_boxed_slice());
                }
                let doc = parse_document_with_descriptor_v2_and_identity(
                    input,
                    Box::leak(Box::new(descriptor)),
                    Some(&$module::START_IDENTITY),
                    stringify!($module),
                )
                .unwrap();
                assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
                let root = doc.tree().root_id();
                let item = doc.tree().root().child(0).unwrap();
                assert_eq!(item.kind_name(), Some("entry"));
                assert_eq!(item.field_name(), Some("item"));
                let err = adze::document::FieldProjectionError::Incomplete {
                    node: item.node_id(),
                };
                // A changed name arm with identical leaves can still
                // describe GLR's retained wrapper and selected number.
                // LR has only the leaf. Neither engine can now certify
                // the concrete accessor promised by the generated binding.
                let streaming = $engine == EngineDispatch::StreamingGlr;
                let expected = if streaming {
                    "_wrapped"
                } else if input == "123!" {
                    "number"
                } else {
                    "name"
                };
                assert_eq!(item.child(0).unwrap().kind_name(), Some(expected));
                if streaming && replacement == 10 && input == "123!" {
                    doc.validate_fields_strict_at(item.node_id()).unwrap();
                } else {
                    assert_eq!(
                        doc.validate_fields_strict_at(item.node_id()),
                        Err(err.clone())
                    );
                }
                assert_eq!(
                    $module::syntax::Entry::try_cast(&doc, item.node_id()).unwrap_err(),
                    err
                );
                assert_eq!(
                    $module::syntax::SourceFile::try_cast(&doc, root).unwrap_err(),
                    err
                );
            }
        }};
    }
    check!(dense_siblings, EngineDispatch::DeterministicLr);
    #[cfg(feature = "glr")]
    check!(paired_siblings, EngineDispatch::StreamingGlr);
}

#[test]
fn hidden_owner_requires_exact_alternatives() {
    use adze::__private::parse_document_with_descriptor_v2_and_identity;
    macro_rules! check {
        ($module:ident, $target:literal, $src:literal) => {{
            for stale in [false, true] {
                let mut descriptor = $module::LANGUAGE_DESCRIPTOR_V2;
                let program = descriptor.field_projection.as_mut().unwrap();
                let mut owners = program.owners.to_vec();
                let index = owners.iter().position(|o| o.owner == $target).unwrap();
                if stale {
                    // Widths still agree, but the number alternative cannot
                    // also certify the missing name branch.
                    let first = owners[index].alternatives[0];
                    owners[index].alternatives = Box::leak(Box::new([first, first]));
                } else {
                    owners.remove(index);
                }
                program.owners = Box::leak(owners.into_boxed_slice());
                let descriptor = Box::leak(Box::new(descriptor));
                let doc = parse_document_with_descriptor_v2_and_identity(
                    $src,
                    descriptor,
                    Some(&$module::START_IDENTITY),
                    stringify!($module),
                )
                .unwrap();
                assert_eq!(doc.outcome(), ParseOutcome::Complete);
                let root = doc.tree().root_id();
                let incomplete = adze::document::FieldProjectionError::Incomplete { node: root };
                assert_eq!(doc.validate_fields_strict_at(root), Err(incomplete.clone()));
                assert_eq!(
                    $module::syntax::SourceFile::try_cast(&doc, root).unwrap_err(),
                    incomplete
                );
            }
        }};
    }
    check!(dense_super, 6, "123!");
    check!(dense_super_optional, 5, "!");
    check!(dense_super_optional, 5, "8!");
    #[cfg(feature = "glr")]
    {
        check!(paired_super_glr, 6, "123!");
        check!(paired_super_optional, 5, "!");
        check!(paired_super_optional, 5, "8!");
    }
}

#[cfg(feature = "query")]
#[test]
fn query_returns_concrete_subtype() {
    use adze::query::{DocumentQueryError, QueryError, compile_query_for_document};
    macro_rules! hoisted {
        ($module:ident) => {{
            for (src, kind) in [("123!", "number"), ("abc!", "name")] {
                let doc = $module::parse_document(src).unwrap();
                let root = $module::syntax::source_file(&doc).unwrap();
                let id = root
                    .part_number()
                    .map(|n| n.node_id())
                    .or_else(|| root.part_name().map(|n| n.node_id()))
                    .unwrap();
                for name in [kind, "_value"] {
                    let source = format!("(source_file part: ({name} @v))");
                    let query = compile_query_for_document(&source, &doc).unwrap();
                    let matches = query.matches_document(&doc).unwrap();
                    assert_eq!(matches.len(), 1);
                    assert_eq!(matches[0].captures[0].node_id, id);
                }
            }
        }};
    }
    hoisted!(dense_hoisted);
    #[cfg(feature = "glr")]
    hoisted!(paired_hoisted);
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
