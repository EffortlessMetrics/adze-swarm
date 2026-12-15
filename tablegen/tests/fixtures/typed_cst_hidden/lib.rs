#![deny(dead_code, unused_imports)]

const GRAMMAR_NAME: &str = "schema_hidden_consumer";
include!(concat!(env!("OUT_DIR"), "/generated.rs"));

#[test]
fn test_normalized_hidden_target_accessor_returns_exact_document_child() {
    use adze::document::{ParseOutcome, SyntaxNode};
    let document = parse_document("x ").expect("present normalized optional parses");
    assert_eq!(
        document.outcome(),
        ParseOutcome::Complete,
        "diagnostics: {:?}",
        document.diagnostics()
    );
    assert!(document.diagnostics().is_empty());
    let root = syntax::source_file(&document).expect("cast actual generated root");
    assert_eq!(document.validate_fields_strict_at(root.node_id()), Ok(()));
    let items = root.value_item();
    let separators = root.value_sep();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].text(), Some("x"));
    assert_eq!(items[0].byte_range(), Some(0..1));
    assert_eq!(separators.len(), 1, "document: {document:?}");
    assert_eq!(separators[0].text(), Some(" "));
    assert_eq!(separators[0].byte_range(), Some(1..2));
    // Independently identify the actual selected native separator. The
    // physical carrier edge is intentionally preserved by #1187.
    let native: Vec<_> = (0..document.tree().node_count())
        .map(|i| {
            document
                .tree()
                .node(adze::document::NodeId::new(i))
                .unwrap()
        })
        .filter(|node| node.grammar_id().0 == 2 && node.byte_range() == (1..2))
        .collect();
    assert_eq!(native.len(), 1);
    assert_eq!(separators[0].node_id(), native[0].node_id());
    let logical: Vec<_> = document
        .field_projection_view(root.node_id(), &["value"])
        .unwrap()
        .nodes("value")
        .map(|target| target.node_id())
        .collect();
    assert_eq!(logical, vec![items[0].node_id(), separators[0].node_id()]);
    let fact = document
        .language()
        .checked_field_semantics(root.node().unwrap().grammar_id(), "value")
        .unwrap()
        .expect("canonical root field fact");
    assert!(fact.required);
    assert!(fact.multiple);
    assert_eq!(
        fact.target_kinds.iter().map(|id| id.0).collect::<Vec<_>>(),
        vec![2, 11]
    );
}

#[test]
fn test_absent_optional_keeps_required_item_without_synthetic_separator() {
    use adze::document::{ParseOutcome, SyntaxNode};
    let document = parse_document("x").expect("absent normalized optional parses");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(document.diagnostics().is_empty());
    assert_eq!(document.tree().root().byte_range(), 0..1);
    let root = syntax::source_file(&document).expect("cast actual generated root");
    assert_eq!(document.validate_fields_strict_at(root.node_id()), Ok(()));
    let items = root.value_item();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].text(), Some("x"));
    assert_eq!(items[0].byte_range(), Some(0..1));
    assert!(root.value_sep().is_empty());
    let logical: Vec<_> = document
        .field_projection_view(root.node_id(), &["value"])
        .unwrap()
        .nodes("value")
        .map(|target| target.node_id())
        .collect();
    assert_eq!(logical, vec![items[0].node_id()]);
    assert!((0..document.tree().node_count()).all(|i| {
        document
            .tree()
            .node(adze::document::NodeId::new(i))
            .unwrap()
            .grammar_id()
            .0
            != 2
    }));
    let fact = document
        .language()
        .checked_field_semantics(root.node().unwrap().grammar_id(), "value")
        .unwrap()
        .expect("canonical root field fact");
    assert!(fact.required);
    assert!(fact.multiple);
    assert_eq!(
        fact.target_kinds.iter().map(|id| id.0).collect::<Vec<_>>(),
        vec![2, 11]
    );
}

#[test]
fn test_fact_only_descriptor_does_not_grant_projection_or_fake_empty_getter() {
    use adze::document::{FieldProjectionError, ParseOutcome};
    let document =
        adze::__private::parse_document_with_descriptor("x ", &LANGUAGE_DESCRIPTOR, GRAMMAR_NAME)
            .unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(
        document
            .language()
            .checked_field_semantics(document.tree().root().grammar_id(), "value")
            .unwrap()
            .is_some()
    );
    let id = document.tree().root_id();
    assert!(
        matches!(syntax::SourceFile::try_cast(&document, id), Err(FieldProjectionError::Unavailable { node }) if node == id)
    );
    assert!(syntax::SourceFile::cast(&document, id).is_none());
    let separator = (0..document.tree().node_count())
        .map(adze::document::NodeId::new)
        .find(|id| document.tree().node(*id).unwrap().grammar_id().0 == 2)
        .unwrap();
    assert!(
        syntax::SepToken::try_cast(&document, separator)
            .unwrap()
            .is_some(),
        "leaf needs no unrelated field capability"
    );
}

#[test]
fn test_recovered_selected_field_path_reports_incomplete() {
    use adze::document::{FieldProjectionError, ParseOutcome};
    let document = parse_document("x?").expect("native recovered document retained");
    assert!(matches!(
        document.validate_fields_strict_at(document.tree().root().node_id()),
        Err(adze::document::FieldProjectionError::Incomplete { .. })
    ));
    assert_ne!(document.outcome(), ParseOutcome::Complete);
    let id = document.tree().root_id();
    assert!(
        matches!(
            syntax::SourceFile::try_cast(&document, id),
            Err(FieldProjectionError::Incomplete { .. })
        ),
        "{document:?}"
    );
    assert!(syntax::SourceFile::cast(&document, id).is_none());
}

#[test]
fn test_projection_transport_rejects_bad_version_slot_and_carrier_alternative() {
    use adze::generated_schema::{GeneratedLanguageDescriptorV2, GeneratedSchemaError};
    let projection = LANGUAGE_DESCRIPTOR_V2.field_projection.unwrap();
    let validate = |program| {
        GeneratedLanguageDescriptorV2 {
            field_projection: Some(program),
            ..LANGUAGE_DESCRIPTOR_V2
        }
        .validate()
    };
    let mut bad = projection;
    bad.format_version = 2;
    assert_eq!(validate(bad), Err(GeneratedSchemaError::InvalidProjection));
    let mut bad = projection;
    bad.schema_revision += 1;
    assert_eq!(validate(bad), Err(GeneratedSchemaError::InvalidProjection));
    for bad_slot in [false, true] {
        let mut owners = projection.owners.to_vec();
        let owner = owners.iter_mut().find(|owner| owner.owner == 10).unwrap();
        let mut alternatives = owner.alternatives.to_vec();
        let mut fields = alternatives[0].fields.to_vec();
        let field = fields
            .iter_mut()
            .find(|field| field.optional.is_some())
            .unwrap();
        if bad_slot {
            field.position = usize::MAX;
        } else {
            field.optional.as_mut().unwrap().present_alternative = usize::MAX;
        }
        alternatives[0].fields = Box::leak(fields.into_boxed_slice());
        owner.alternatives = Box::leak(alternatives.into_boxed_slice());
        let bad = adze::generated_schema::GeneratedFieldProjectionV1 {
            owners: Box::leak(owners.into_boxed_slice()),
            ..projection
        };
        assert_eq!(validate(bad), Err(GeneratedSchemaError::InvalidProjection));
    }
    // The alternative dimension is identity-bearing: a duplicated alternative
    // and a dropped alternative both leave the owner partially admitted.
    for duplicate in [true, false] {
        let mut owners = projection.owners.to_vec();
        let owner = owners.iter_mut().find(|owner| owner.owner == 10).unwrap();
        let mut alternatives = owner.alternatives.to_vec();
        if duplicate {
            let repeated = alternatives[0];
            alternatives.push(repeated);
        } else {
            alternatives.pop();
        }
        owner.alternatives = Box::leak(alternatives.into_boxed_slice());
        let bad = adze::generated_schema::GeneratedFieldProjectionV1 {
            owners: Box::leak(owners.into_boxed_slice()),
            ..projection
        };
        assert_eq!(validate(bad), Err(GeneratedSchemaError::InvalidProjection));
    }
    // A hidden-helper transition names a different identity than its target and
    // needs revision 4; neither is inferable from the slot alone.
    for revision in [projection.projection_revision, 3] {
        let mut owners = projection.owners.to_vec();
        let owner = owners.iter_mut().find(|owner| owner.owner == 10).unwrap();
        let mut alternatives = owner.alternatives.to_vec();
        let mut fields = alternatives[0].fields.to_vec();
        let field = fields
            .iter_mut()
            .find(|field| field.optional.is_none())
            .unwrap();
        field.transparent = Some(adze::generated_schema::GeneratedTransparentCarrier {
            helper: field.target,
            position: 0,
        });
        alternatives[0].fields = Box::leak(fields.into_boxed_slice());
        owner.alternatives = Box::leak(alternatives.into_boxed_slice());
        let bad = adze::generated_schema::GeneratedFieldProjectionV1 {
            owners: Box::leak(owners.into_boxed_slice()),
            projection_revision: revision,
            ..projection
        };
        assert_eq!(validate(bad), Err(GeneratedSchemaError::InvalidProjection));
    }
}

pub mod foreign {
    const GRAMMAR_NAME: &str = "schema_hidden_consumer";
    include!(concat!(env!("OUT_DIR"), "/foreign_generated.rs"));
}
#[test]
fn test_foreign_grammar_id_collision_does_not_grant_generated_leaf_wrapper() {
    use adze::document::{NodeId, ParseOutcome};
    let document = foreign::parse_document("z").unwrap();
    assert_eq!(
        document.language().name(),
        GRAMMAR_NAME,
        "grammar names can collide too"
    );
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(document.diagnostics().is_empty());
    // This entire generated module has no field accessors. It must compile
    // under the same strict lint policy and still admit its own checked root.
    let own_root = foreign::syntax::SourceFile::try_cast(&document, document.tree().root_id())
        .expect("fieldless checked cast")
        .expect("own grammar root");
    assert_eq!(
        adze::document::SyntaxNode::node_id(&own_root),
        document.tree().root_id()
    );
    let id = (0..document.tree().node_count())
        .map(NodeId::new)
        .find(|id| document.tree().node(*id).unwrap().grammar_name() == Some("foreign_token"))
        .unwrap();
    assert_eq!(document.tree().node(id).unwrap().grammar_id().0, 2);
    assert_eq!(document.tree().node(id).unwrap().utf8_text().unwrap(), "z");
    assert!(!std::ptr::eq(&LANGUAGE, &foreign::LANGUAGE));
    assert!(
        syntax::SepToken::try_cast(&document, id).unwrap().is_none(),
        "grammar-local numeric IDs cannot identify another grammar's typed wrapper"
    );
}

#[test]
fn test_revision_one_keeps_positional_optional_presence() {
    use adze::document::SyntaxNode;
    for (source, separators) in [("x ", 1), ("x", 0)] {
        let mut descriptor = LANGUAGE_DESCRIPTOR_V2;
        descriptor
            .field_projection
            .as_mut()
            .unwrap()
            .projection_revision = 1;
        assert_eq!(descriptor.validate(), Ok(()));
        let descriptor = Box::leak(Box::new(descriptor));
        let document = adze::__private::parse_document_with_descriptor_v2_and_identity(
            source,
            descriptor,
            Some(&START_IDENTITY),
            GRAMMAR_NAME,
        )
        .unwrap();
        let root = syntax::source_file(&document).unwrap();
        assert_eq!(root.value_item()[0].text(), Some("x"));
        assert_eq!(root.value_sep().len(), separators);
        assert_eq!(document.validate_fields_strict_at(root.node_id()), Ok(()));
    }
}

#[cfg(test)]
mod external_field_consumer {
    #![allow(dead_code)]
    const GRAMMAR_NAME: &str = "external_field_consumer";
    include!(concat!(env!("OUT_DIR"), "/mixed.rs"));

    #[test]
    fn preserved_accessor_and_external_accessor_coexist() {
        use adze::document::SyntaxNode;
        let document = parse_document("x").unwrap();
        assert!(document.diagnostics().is_empty());
        let root = syntax::source_file(&document).unwrap();
        let text: Option<&str> = root.text();
        assert_eq!(text, Some("x"));
        assert_eq!(root.node_id(), document.tree().root_id());
        assert!(root.text_1().is_none());
        assert!(root.node_id_1().is_none());
        assert!(root.async_1().is_none());
        assert!(root.gen_1().is_none());
        let legacy: Vec<syntax::Item<'_>> = root.value();
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].text(), Some("x"));
        assert_eq!(root.value_item()[0].node_id(), legacy[0].node_id());
        let absent: Vec<syntax::IndentToken<'_>> = root.value_indent();
        assert!(absent.is_empty());
    }
}

#[cfg(test)]
pub mod variants {
    use adze::document::{ParseOutcome, SyntaxNode};
    use adze::generated_schema::GeneratedSchemaError;
    const GRAMMAR_NAME: &str = "schema_hidden_variants";
    include!(concat!(env!("OUT_DIR"), "/variants.rs"));

    #[test]
    fn test_hoisted_repeated_and_absent_fields() {
        assert_eq!(LANGUAGE_DESCRIPTOR_V2.validate(), Ok(()));
        for (source, numbers, words) in [
            ("7,8,9", vec![("7", 0..1), ("9", 4..5)], vec![]),
            ("word", vec![], vec!["word"]),
            ("-", vec![], vec![]),
        ] {
            let doc = parse_document(source).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Complete);
            let root = syntax::source_file(&doc).unwrap();
            assert_eq!(doc.validate_fields_strict_at(root.node_id()), Ok(()));
            assert_eq!(
                root.value_num()
                    .iter()
                    .map(|n| (n.text().unwrap(), n.byte_range().unwrap()))
                    .collect::<Vec<_>>(),
                numbers,
            );
            assert_eq!(
                root.value_word()
                    .iter()
                    .map(|n| n.text().unwrap())
                    .collect::<Vec<_>>(),
                words
            );
        }
    }

    #[test]
    fn test_reject_stale_or_duplicate_inner_occurrence() {
        assert_eq!(LANGUAGE_DESCRIPTOR_V2.validate(), Ok(()));
        for stale_slot in [2, 4] {
            let mut descriptor = LANGUAGE_DESCRIPTOR_V2;
            let program = descriptor.field_projection.as_mut().unwrap();
            let mut owners = program.owners.to_vec();
            let owner = owners.iter_mut().find(|o| o.owner == 10).unwrap();
            let mut alternatives = owner.alternatives.to_vec();
            let numbers = alternatives.iter_mut().find(|a| a.rhs == [11]).unwrap();
            let mut fields = numbers.fields.to_vec();
            let carrier = fields[0].transparent.as_mut().unwrap();
            assert_eq!(carrier.position, 0);
            carrier.position = stale_slot;
            numbers.fields = Box::leak(fields.into_boxed_slice());
            owner.alternatives = Box::leak(alternatives.into_boxed_slice());
            program.owners = Box::leak(owners.into_boxed_slice());
            assert_eq!(
                descriptor.validate(),
                Err(GeneratedSchemaError::InvalidProjection)
            );
        }
    }
}

#[cfg(test)]
pub mod split {
    use adze::document::{NodeId, ParseOutcome, SyntaxNode};
    use adze::generated_schema::GeneratedSchemaError;
    const GRAMMAR_NAME: &str = "schema_split_repeat_one";
    include!(concat!(env!("OUT_DIR"), "/split.rs"));

    #[test]
    fn test_required_repeat_on_an_optimized_alternative() {
        assert_eq!(LANGUAGE_DESCRIPTOR_V2.validate(), Ok(()));
        for (source, numbers, words) in [
            ("7", vec!["7"], vec![]),
            ("78", vec!["7", "8"], vec![]),
            ("abc", vec![], vec!["abc"]),
        ] {
            let doc = parse_document(source).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Complete);
            let id = (0..doc.tree().node_count())
                .map(NodeId::new)
                .find(|id| doc.tree().node(*id).unwrap().kind_name() == Some("Payload"))
                .unwrap();
            let typed = syntax::Payload::try_cast(&doc, id).unwrap().unwrap();
            assert_eq!(
                typed
                    .value_num()
                    .iter()
                    .map(|t| t.text().unwrap())
                    .collect::<Vec<_>>(),
                numbers
            );
            assert_eq!(
                typed
                    .value_word()
                    .iter()
                    .map(|t| t.text().unwrap())
                    .collect::<Vec<_>>(),
                words
            );
        }

        // The mandatory entry must actually lead to the loop. A stale
        // two-symbol entry with the same native width cannot qualify.
        let mut descriptor = LANGUAGE_DESCRIPTOR_V2;
        let projection = descriptor.field_projection.as_mut().unwrap();
        let mut owners = projection.owners.to_vec();
        let field = owners
            .iter()
            .flat_map(|o| o.alternatives)
            .flat_map(|a| a.fields)
            .find(|f| f.repeat.is_some())
            .unwrap();
        let repeat = field.repeat.unwrap();
        assert_ne!(repeat.entry, repeat.helper);
        let entry = owners.iter_mut().find(|o| o.owner == repeat.entry).unwrap();
        let mut rules = entry.alternatives.to_vec();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].rhs, [field.target, repeat.helper]);
        rules[0].rhs = Box::leak(vec![field.target, field.target].into_boxed_slice());
        entry.alternatives = Box::leak(rules.into_boxed_slice());
        projection.owners = Box::leak(owners.into_boxed_slice());
        assert_eq!(
            descriptor.validate(),
            Err(GeneratedSchemaError::InvalidProjection)
        );
    }
}
