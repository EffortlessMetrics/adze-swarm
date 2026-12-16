//! Co-generated canonical facts, identity rejection, and ABI-only availability.
#![cfg(feature = "pure-rust")]

use adze::document::{ChildValidationError, FieldSchemaAvailability, FieldValidationError};
use adze::generated_schema::{
    GeneratedChildFact, GeneratedFieldFact, GeneratedLanguageDescriptor, GeneratedSchemaError,
    GeneratedSubtypeFact,
};
use adze_example::arithmetic::grammar as arithmetic;
use adze_example::fielded_typed_cst_contract::grammar as pair;
use adze_ir::SymbolId;

fn generated_status() -> FieldSchemaAvailability {
    FieldSchemaAvailability::Generated {
        format_version: 1,
        schema_revision: 1,
    }
}

#[test]
fn test_pair_descriptor_carries_canonical_owner_targets_and_cardinality() {
    let descriptor = &pair::LANGUAGE_DESCRIPTOR;
    assert_eq!(descriptor.validate(), Ok(()));
    assert_eq!(
        descriptor.field_schema.public_symbols,
        &[0, 5, 6, 1, 2, 3, 4]
    );
    let document = pair::parse_document("123+").unwrap();
    assert_eq!(
        document.language().field_schema_availability(),
        generated_status()
    );
    for (name, target) in [("left", 5), ("right", 6)] {
        let fact = document
            .language()
            .checked_field_semantics(SymbolId(4), name)
            .unwrap()
            .unwrap();
        assert_eq!(fact.target_kinds, vec![SymbolId(target)]);
        assert!(fact.required);
        assert!(!fact.multiple);
    }
    assert_eq!(
        document
            .language()
            .checked_field_semantics(SymbolId(4), "missing"),
        Ok(None)
    );
    assert_eq!(document.validate_fields(), Ok(()));
    let pair_owner = (0..document.tree().node_count())
        .map(adze::document::NodeId::new)
        .find(|id| document.tree().node(*id).unwrap().grammar_id() == SymbolId(4))
        .unwrap();
    assert_eq!(document.validate_fields_strict_at(pair_owner), Ok(()));
}

#[test]
fn test_descriptor_rejects_same_tables_attached_to_different_native_object() {
    // Copy only Copy fields; the second native object has precisely the same
    // counts and pointers, but a different language identity.
    let language = pair::LANGUAGE_DESCRIPTOR.language;
    macro_rules! copy_language {
        ($($field:ident),* $(,)?) => { adze::pure_parser::TSLanguage { $($field: language.$field),* } };
    }
    let other = Box::leak(Box::new(copy_language!(
        version,
        symbol_count,
        alias_count,
        token_count,
        external_token_count,
        state_count,
        large_state_count,
        production_id_count,
        field_count,
        max_alias_sequence_length,
        production_id_map,
        parse_table,
        small_parse_table,
        small_parse_table_map,
        parse_actions,
        symbol_names,
        field_names,
        field_map_slices,
        field_map_entries,
        symbol_metadata,
        public_symbol_map,
        alias_map,
        alias_sequences,
        lex_modes,
        lex_fn,
        keyword_lex_fn,
        keyword_capture_token,
        external_scanner,
        primary_state_ids,
        production_lhs_index,
        production_count,
        eof_symbol,
        rules,
        rule_count,
    )));
    let descriptor = GeneratedLanguageDescriptor {
        language: other,
        ..pair::LANGUAGE_DESCRIPTOR
    };
    assert_eq!(
        descriptor.validate(),
        Err(GeneratedSchemaError::LanguageIdentity)
    );
    let descriptor = Box::leak(Box::new(descriptor));
    assert!(adze::__private::parse_document_with_descriptor("123+", descriptor, "wrong").is_err());
}

#[test]
fn test_descriptor_rejects_changed_public_identity_snapshot() {
    let mut descriptor = pair::LANGUAGE_DESCRIPTOR;
    descriptor.field_schema.public_symbols = &[0, 6, 5, 1, 2, 3, 4];
    assert_eq!(
        descriptor.validate(),
        Err(GeneratedSchemaError::PublicSymbols)
    );
    descriptor.field_schema.public_symbols = &[0, 5, 6];
    assert_eq!(
        descriptor.validate(),
        Err(GeneratedSchemaError::PublicSymbols)
    );
}

#[test]
fn test_descriptor_rejects_changed_field_name_snapshot() {
    let mut descriptor = pair::LANGUAGE_DESCRIPTOR;
    descriptor.field_schema.field_names = &["right", "left"];
    assert_eq!(descriptor.validate(), Err(GeneratedSchemaError::FieldNames));
    descriptor.field_schema.field_names = &["left"];
    assert_eq!(descriptor.validate(), Err(GeneratedSchemaError::FieldNames));
}

#[test]
fn test_descriptor_rejects_unsupported_format_and_semantic_revision() {
    let mut descriptor = pair::LANGUAGE_DESCRIPTOR;
    descriptor.field_schema.format_version = 999;
    assert_eq!(
        descriptor.validate(),
        Err(GeneratedSchemaError::UnsupportedFormat(999))
    );
    descriptor = pair::LANGUAGE_DESCRIPTOR;
    descriptor.field_schema.schema_revision = 999;
    assert_eq!(
        descriptor.validate(),
        Err(GeneratedSchemaError::UnsupportedRevision(999))
    );
}

#[test]
fn test_descriptor_rejects_unknown_fact_references_and_duplicate_facts() {
    let invalid: &[&[GeneratedFieldFact]] = &[
        &[GeneratedFieldFact {
            owner: 999,
            name: "left",
            required: true,
            multiple: false,
            targets: &[5],
        }],
        &[GeneratedFieldFact {
            owner: 5,
            name: "left",
            required: true,
            multiple: false,
            targets: &[5],
        }],
        &[GeneratedFieldFact {
            owner: 4,
            name: "missing",
            required: true,
            multiple: false,
            targets: &[5],
        }],
        &[GeneratedFieldFact {
            owner: 4,
            name: "left",
            required: true,
            multiple: false,
            targets: &[999],
        }],
        &[GeneratedFieldFact {
            owner: 4,
            name: "left",
            required: true,
            multiple: false,
            targets: &[5, 5],
        }],
        &[
            GeneratedFieldFact {
                owner: 4,
                name: "left",
                required: true,
                multiple: false,
                targets: &[5],
            },
            GeneratedFieldFact {
                owner: 4,
                name: "left",
                required: true,
                multiple: false,
                targets: &[5],
            },
        ],
    ];
    for facts in invalid {
        let mut descriptor = pair::LANGUAGE_DESCRIPTOR;
        descriptor.field_schema.facts = facts;
        assert!(matches!(
            descriptor.validate(),
            Err(GeneratedSchemaError::InvalidFact { .. })
        ));
    }
}

#[test]
fn test_abi_only_documents_explicitly_lack_schema_even_when_they_have_field_names() {
    for source in ["123+", "?"] {
        let document =
            adze::__private::parse_document(source, pair::language, "pair ABI only").unwrap();
        assert_eq!(
            document.language().field_schema_availability(),
            FieldSchemaAvailability::Unavailable
        );
        assert!(
            document
                .language()
                .checked_field_semantics(SymbolId(4), "left")
                .is_err()
        );
        assert!(
            document
                .language()
                .field_semantics(SymbolId(4), "left")
                .is_none()
        );
        assert_eq!(
            document.validate_fields(),
            Err(FieldValidationError::SchemaUnavailable)
        );
        if source == "?" {
            assert!(document.metadata().error_count > 0);
        }
    }
}

#[test]
fn test_generated_lr_error_documents_keep_canonical_schema() {
    for source in ["123", "?"] {
        let document = pair::parse_document(source).unwrap();
        assert!(document.metadata().error_count > 0);
        assert_eq!(
            document.language().field_schema_availability(),
            generated_status()
        );
        assert_eq!(
            document
                .language()
                .checked_field_semantics(SymbolId(4), "right")
                .unwrap()
                .unwrap()
                .target_kinds,
            vec![SymbolId(6)]
        );
    }
}

#[cfg(feature = "glr")]
#[test]
fn test_real_streaming_glr_success_and_error_documents_keep_generated_facts() {
    use adze_example::fielded_ambiguous_schema_contract::grammar as conflicted;
    let descriptor = &conflicted::LANGUAGE_DESCRIPTOR;
    // The Number alternative omits all three Binary fields, so each is
    // optional at Expr owner 3; recursion targets Expr and the operator is 4.
    let facts: Vec<_> = descriptor
        .field_schema
        .facts
        .iter()
        .map(|fact| {
            (
                fact.owner,
                fact.name,
                fact.required,
                fact.multiple,
                fact.targets,
            )
        })
        .collect();
    assert_eq!(
        facts,
        vec![
            (3, "left", false, false, &[3][..]),
            (3, "operator", false, false, &[4][..]),
            (3, "right", false, false, &[3][..]),
        ]
    );
    let table = adze::decoder::decode_parse_table(descriptor.language);
    assert_eq!(
        adze::__private::engine_dispatch_for_table(descriptor.language, &table),
        adze::__private::EngineDispatch::StreamingGlr
    );
    for source in ["1+2+3", "1+", "?"] {
        let document = conflicted::parse_document(source).unwrap();
        assert_eq!(
            document.language().field_schema_availability(),
            generated_status()
        );
        for fact in descriptor.field_schema.facts {
            let actual = document
                .language()
                .checked_field_semantics(SymbolId(fact.owner), fact.name)
                .unwrap()
                .unwrap();
            assert_eq!(
                actual.target_kinds,
                fact.targets
                    .iter()
                    .copied()
                    .map(SymbolId)
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                (actual.required, actual.multiple),
                (fact.required, fact.multiple)
            );
        }
        assert!(!descriptor.field_schema.facts.is_empty());
        if source != "1+2+3" {
            assert!(document.metadata().error_count > 0);
        } else {
            assert_eq!(document.metadata().error_count, 0);
            assert_eq!(document.validate_fields(), Ok(()));
        }
        let raw = adze::__private::parse_document(source, conflicted::language, "raw conflicted")
            .unwrap();
        assert_eq!(
            raw.language().field_schema_availability(),
            FieldSchemaAvailability::Unavailable
        );
        assert_eq!(
            raw.validate_fields(),
            Err(FieldValidationError::SchemaUnavailable)
        );
    }
}

#[test]
fn test_generated_transport_carries_child_semantics_and_validates_children() {
    // Arithmetic tuple variants carry unfielded children; the generated
    // sidecar must transport those facts, not leave validate_children
    // SchemaUnavailable (the CompleteIR oracle computes them from grammar).
    let descriptor = &arithmetic::LANGUAGE_DESCRIPTOR;
    assert_eq!(descriptor.validate(), Ok(()));
    assert!(
        !descriptor.field_schema.children.is_empty(),
        "generated sidecar must carry child facts: {:?}",
        descriptor.field_schema.children
    );
    let document = arithmetic::parse_document("1 - 2").unwrap();
    assert_eq!(document.validate_children(), Ok(()));
    assert_eq!(document.validate_fields(), Ok(()));
    for fact in descriptor.field_schema.children {
        let actual = document
            .language()
            .checked_child_semantics(SymbolId(fact.owner))
            .unwrap()
            .unwrap_or_else(|| panic!("generated child fact for owner {} transported", fact.owner));
        assert_eq!(
            actual.target_kinds,
            fact.targets
                .iter()
                .copied()
                .map(SymbolId)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            (actual.required, actual.multiple),
            (fact.required, fact.multiple)
        );
    }
    for fact in descriptor.field_schema.subtypes {
        assert_eq!(
            document.language().subtypes(SymbolId(fact.supertype)),
            fact.targets
                .iter()
                .copied()
                .map(SymbolId)
                .collect::<Vec<_>>()
        );
        for target in fact.targets {
            assert!(
                document
                    .language()
                    .is_subtype_of(SymbolId(*target), SymbolId(fact.supertype))
            );
        }
    }
    // Pair has only fielded children: absent child grant is Ok(None), not unavailable.
    let pair_doc = pair::parse_document("123+").unwrap();
    assert_eq!(pair_doc.validate_children(), Ok(()));
    assert_eq!(
        pair_doc.language().checked_child_semantics(SymbolId(4)),
        Ok(None)
    );
}

#[test]
fn test_abi_only_validate_children_is_schema_unavailable() {
    let document =
        adze::__private::parse_document("1 - 2", arithmetic::language, "arithmetic ABI only")
            .unwrap();
    assert_eq!(
        document.validate_children(),
        Err(ChildValidationError::SchemaUnavailable)
    );
    assert!(
        document
            .language()
            .checked_child_semantics(SymbolId(1))
            .is_err()
    );
}

#[test]
fn test_descriptor_rejects_invalid_child_and_subtype_facts() {
    let invalid_children: &[&[GeneratedChildFact]] = &[
        &[GeneratedChildFact {
            owner: 999,
            required: true,
            multiple: false,
            targets: &[5],
        }],
        &[GeneratedChildFact {
            owner: 4,
            required: true,
            multiple: false,
            targets: &[999],
        }],
        &[GeneratedChildFact {
            owner: 4,
            required: true,
            multiple: false,
            targets: &[],
        }],
        &[
            GeneratedChildFact {
                owner: 4,
                required: true,
                multiple: false,
                targets: &[5],
            },
            GeneratedChildFact {
                owner: 4,
                required: false,
                multiple: true,
                targets: &[6],
            },
        ],
    ];
    for children in invalid_children {
        let mut descriptor = pair::LANGUAGE_DESCRIPTOR;
        descriptor.field_schema.children = children;
        assert!(
            matches!(
                descriptor.validate(),
                Err(GeneratedSchemaError::InvalidChildFact { .. })
            ),
            "children {children:?} must be rejected"
        );
    }
    let invalid_subtypes: &[&[GeneratedSubtypeFact]] = &[
        &[GeneratedSubtypeFact {
            supertype: 999,
            targets: &[5],
        }],
        &[GeneratedSubtypeFact {
            supertype: 4,
            targets: &[4],
        }],
        &[GeneratedSubtypeFact {
            supertype: 4,
            targets: &[999],
        }],
        &[GeneratedSubtypeFact {
            supertype: 4,
            targets: &[],
        }],
    ];
    for subtypes in invalid_subtypes {
        let mut descriptor = pair::LANGUAGE_DESCRIPTOR;
        descriptor.field_schema.subtypes = subtypes;
        assert!(
            matches!(
                descriptor.validate(),
                Err(GeneratedSchemaError::InvalidSubtypeFact { .. })
            ),
            "subtypes {subtypes:?} must be rejected"
        );
    }
}

#[test]
fn test_projection_revisions_preserve_legacy_positional_and_reject_unknown() {
    assert_eq!(
        pair::LANGUAGE_DESCRIPTOR_V2
            .field_projection
            .unwrap()
            .projection_revision,
        4
    );
    for revision in [1, 2, 3, 4] {
        let mut descriptor = pair::LANGUAGE_DESCRIPTOR_V2;
        descriptor
            .field_projection
            .as_mut()
            .unwrap()
            .projection_revision = revision;
        assert_eq!(descriptor.validate(), Ok(()));
        let descriptor = Box::leak(Box::new(descriptor));
        let document = adze::__private::parse_document_with_descriptor_v2_and_identity(
            "123+",
            descriptor,
            Some(&pair::START_IDENTITY),
            "pair",
        )
        .unwrap();
        let owner = (0..document.tree().node_count())
            .map(adze::document::NodeId::new)
            .find(|id| document.tree().node(*id).unwrap().grammar_id() == SymbolId(4))
            .unwrap();
        let view = document
            .field_projection_view(owner, &["left", "right"])
            .unwrap();
        let left = view.nodes("left").next().unwrap().node_id();
        assert_eq!(
            document.tree().node(left).unwrap().utf8_text().unwrap(),
            "123"
        );
        assert_eq!(document.validate_fields_strict_at(owner), Ok(()));
    }
    for revision in [0, 5, u32::MAX] {
        let mut descriptor = pair::LANGUAGE_DESCRIPTOR_V2;
        descriptor
            .field_projection
            .as_mut()
            .unwrap()
            .projection_revision = revision;
        assert!(matches!(
            descriptor.validate(),
            Err(GeneratedSchemaError::InvalidProjection)
        ));
    }
}

#[test]
fn annotated_repetition_schema_and_typed_children_preserve_cardinality_and_order() {
    use adze::document::SyntaxNode;
    use adze_example::repetitions::{grammar as required, grammar2 as plain, grammar3 as nullable};

    let document = required::parse_document("3, 40,5").unwrap();
    let id = required::syntax::source_file(&document)
        .unwrap()
        .child(0)
        .unwrap()
        .node_id();
    let owner = required::syntax::NumberList::try_cast(&document, id)
        .unwrap()
        .unwrap();
    let numbers = owner.numbers();
    let values: Vec<_> = numbers
        .iter()
        .map(|number| (number.text().unwrap(), number.byte_range().unwrap()))
        .collect();
    assert_eq!(values, [("3", 0..1), ("40", 3..5), ("5", 6..7)]);
    let facts = document
        .language()
        .checked_field_semantics(owner.node().unwrap().grammar_id(), "numbers")
        .unwrap()
        .unwrap();
    assert!(facts.required && facts.multiple);
    assert_eq!(
        facts.target_kinds,
        [numbers[0].node().unwrap().grammar_id()]
    );
    let ast: required::NumberList = document.ast().unwrap();
    assert_eq!(ast.numbers.span, (0, 7));
    assert_eq!(
        ast.numbers
            .value
            .iter()
            .map(|n| (n.value, n.span))
            .collect::<Vec<_>>(),
        [(3, (0, 1)), (40, (3, 5)), (5, (6, 7))]
    );

    for (source, values) in [
        ("", vec![]),
        ("8", vec!["8"]),
        ("8 9 10", vec!["8", "9", "10"]),
    ] {
        let document = plain::parse_document(source).unwrap();
        let id = plain::syntax::source_file(&document)
            .unwrap()
            .child(0)
            .unwrap()
            .node_id();
        let owner = plain::syntax::NumberList::try_cast(&document, id)
            .unwrap()
            .unwrap();
        let facts = document
            .language()
            .checked_field_semantics(owner.node().unwrap().grammar_id(), "numbers")
            .unwrap()
            .unwrap();
        assert!(!facts.required && facts.multiple);
        let typed = owner.numbers();
        assert_eq!(
            typed.iter().map(|n| n.text().unwrap()).collect::<Vec<_>>(),
            values
        );
        let view = document.field_projection_view(id, &["numbers"]).unwrap();
        assert_eq!(
            typed.iter().map(SyntaxNode::node_id).collect::<Vec<_>>(),
            view.nodes("numbers")
                .map(|n| n.node_id())
                .collect::<Vec<_>>()
        );
    }

    // Unadmitted nullable elements retain zero-width occurrences.
    assert_eq!(
        nullable::LANGUAGE_DESCRIPTOR_V2
            .field_projection
            .unwrap()
            .projection_revision,
        4
    );
    let ast: nullable::NumberList = nullable::parse_document("8,,9,").unwrap().ast().unwrap();
    assert_eq!(
        ast.numbers
            .value
            .iter()
            .map(|n| (n.value, n.span))
            .collect::<Vec<_>>(),
        [
            (Some(8), (0, 1)),
            (None, (2, 2)),
            (Some(9), (3, 4)),
            (None, (5, 5))
        ]
    );
}

#[test]
fn generated_vector_program_rejects_stale_and_incomplete_transitions() {
    use adze::generated_schema::{GeneratedFieldOccurrence, GeneratedLanguageDescriptorV2};
    use adze_example::fielded_cardinality_contract::grammar;

    fn modified(edit: impl FnOnce(&mut GeneratedFieldOccurrence)) -> GeneratedLanguageDescriptorV2 {
        let mut descriptor = grammar::LANGUAGE_DESCRIPTOR_V2;
        let projection = descriptor.field_projection.as_mut().unwrap();
        let mut owners = projection.owners.to_vec();
        let owner = owners
            .iter_mut()
            .find(|owner| {
                owner
                    .alternatives
                    .iter()
                    .flat_map(|a| a.fields)
                    .any(|f| f.name == "item")
            })
            .unwrap();
        let mut alternatives = owner.alternatives.to_vec();
        let mut fields = alternatives[0].fields.to_vec();
        edit(fields.iter_mut().find(|f| f.name == "item").unwrap());
        alternatives[0].fields = fields.leak();
        owner.alternatives = alternatives.leak();
        projection.owners = owners.leak();
        descriptor
    }

    let descriptor = grammar::LANGUAGE_DESCRIPTOR_V2;
    assert_eq!(descriptor.validate(), Ok(()));
    assert_eq!(descriptor.field_projection.unwrap().projection_revision, 5);
    for revision in [4, 6] {
        let mut stale = descriptor;
        stale.field_projection.as_mut().unwrap().projection_revision = revision;
        assert_eq!(
            stale.validate(),
            Err(GeneratedSchemaError::InvalidProjection)
        );
    }
    for stale in [
        modified(|field| field.transparent = None),
        modified(|field| field.optional = None),
        modified(|field| field.repeat.as_mut().unwrap().entry = field.target),
        modified(|field| field.repeat.as_mut().unwrap().recursive_alternative = 0),
        modified(|field| field.transparent.as_mut().unwrap().position = 0),
        modified(|field| field.transparent.as_mut().unwrap().helper = field.target),
    ] {
        assert_eq!(
            stale.validate(),
            Err(GeneratedSchemaError::InvalidProjection)
        );
    }
}

#[test]
fn selected_vector_rejects_a_same_width_wrong_separator_without_losing_the_tree() {
    use adze::document::{FieldProjectionError, SyntaxNode};
    use adze_example::fielded_cardinality_contract::grammar;

    // Native rule widths cannot attest to a delimiter identity. The selected
    // carrier must match that identity before any original edges are moved.
    let mut descriptor = grammar::LANGUAGE_DESCRIPTOR_V2;
    let projection = descriptor.field_projection.as_mut().unwrap();
    let mut owners = projection.owners.to_vec();
    let field = owners
        .iter()
        .flat_map(|owner| owner.alternatives)
        .flat_map(|rule| rule.fields)
        .find(|field| field.name == "item")
        .unwrap();
    let wrong_delimiter = owners
        .iter()
        .flat_map(|owner| owner.alternatives)
        .flat_map(|rule| rule.fields)
        .find(|field| field.name == "_open")
        .unwrap()
        .target;
    let tail = owners
        .iter_mut()
        .find(|owner| owner.owner == field.transparent.unwrap().helper)
        .unwrap();
    let mut rules = tail.alternatives.to_vec();
    let mut rhs = rules[0].rhs.to_vec();
    rhs[0] = wrong_delimiter;
    rules[0].rhs = rhs.leak();
    tail.alternatives = rules.leak();
    projection.owners = owners.leak();
    assert_eq!(descriptor.validate(), Ok(()));

    let document = adze::__private::parse_document_with_descriptor_v2_and_identity(
        "(1)[7]{8,9}",
        Box::leak(Box::new(descriptor)),
        Some(&grammar::START_IDENTITY),
        "fielded_cardinality_contract",
    )
    .unwrap();
    let root = grammar::syntax::source_file(&document)
        .unwrap()
        .child(0)
        .unwrap();
    let list = root.child_by_field_name("list").unwrap();
    assert_eq!(
        document.validate_fields_strict_at(list.node_id()),
        Err(FieldProjectionError::Incomplete {
            node: list.node_id()
        })
    );
    let physical = list.child_by_field_name("item").unwrap();
    assert_eq!(physical.kind_name(), Some("List_item_vec_contents"));
    assert_eq!(physical.utf8_text().unwrap(), "8,9");
}
