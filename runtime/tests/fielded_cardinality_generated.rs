//! Generated acceptance fixture for canonical field targets and cardinality.
//!
//! The grammar under test is an actual annotated Rust grammar
//! (`example/src/fielded_cardinality_contract.rs`), so these assertions cover
//! the real expansion -> generation -> document path rather than a hand-built
//! IR fixture. Every expected value comes from the grammar's own surface and
//! from the observed tree; nothing is copied out of the generated metadata, so
//! two consumers sharing one wrong generator cannot make a test pass.
//!
//! A repeated Rust field supplies zero or more concrete element edges.
//! Inlined enum alternatives select a field by its token and label.

#![cfg(feature = "pure-rust")]

use adze::document::{AdzeDocument, AdzeNode, FieldSchemaAvailability, NodeId, SyntaxNode};
use adze_example::fielded_cardinality_contract::grammar as cardinality;
use adze_example::fielded_cardinality_contract::repeated_binding;
use adze_ir::SymbolId;

#[test]
fn generated_word_and_display_literal_keep_distinct_typed_arms() {
    use adze_example::fielded_cardinality_contract::shared_word::{self, Choice};
    let marker = "_/[a-z]+/";
    for (source, expected) in [
        (
            "abc",
            Choice::Id {
                value: "abc".into(),
            },
        ),
        (
            marker,
            Choice::Marker {
                value: marker.into(),
            },
        ),
    ] {
        let document = shared_word::parse_document(source).unwrap();
        assert!(
            document.diagnostics().is_empty(),
            "{:?}",
            document.diagnostics()
        );
        assert_eq!(shared_word::parse(source).unwrap(), expected);
        assert_eq!(document.ast::<Choice>().unwrap(), expected);
        let child = kind_named(&document, "Choice")
            .child_by_field_name("value")
            .unwrap();
        assert_eq!(child.byte_range(), 0..source.len());
        assert_eq!(child.child_count(), 1);
        assert_eq!(child.child(0).unwrap().utf8_text().unwrap(), source);
    }
}

#[test]
fn generated_enum_uses_the_wrapper_when_token_kinds_collide() {
    use adze_example::fielded_cardinality_contract::shared_kind::{self, Choice};

    let prefixed = "!_/[0-9]+/";
    let expected = Choice::Prefixed((), ());
    assert_eq!(shared_kind::parse(prefixed).unwrap(), expected);
    assert_eq!(
        shared_kind::parse_document(prefixed)
            .unwrap()
            .ast::<Choice>()
            .unwrap(),
        expected
    );

    let marker = "_/[0-9]+/";
    let mut wrappers = Vec::new();
    for (input, expected) in [
        ("7", Choice::Number { n: 7 }),
        (
            marker,
            Choice::Marker {
                text: marker.to_owned(),
            },
        ),
    ] {
        let document = shared_kind::parse_document(input).unwrap();
        assert!(
            document.diagnostics().is_empty(),
            "{:?}",
            document.diagnostics()
        );
        assert_eq!(shared_kind::parse(input).unwrap(), expected);
        assert_eq!(document.ast::<Choice>().unwrap(), expected);
        let parent = kind_named(&document, "Choice");
        let child = parent.child_by_field_name("value").unwrap();
        assert_eq!(child.byte_range(), 0..input.len());
        assert_eq!(child.child_count(), 1);
        let token = child.child(0).unwrap();
        assert_eq!(token.utf8_text().unwrap(), input);
        assert_eq!(token.byte_range(), 0..input.len());
        wrappers.push(child.grammar_id());
    }
    assert_ne!(wrappers[0], wrappers[1]);
    let overflow = shared_kind::parse_document("256").unwrap();
    assert!(overflow.diagnostics().is_empty());
    for result in [overflow.ast::<Choice>(), shared_kind::parse("256")] {
        assert_overflow(result.unwrap_err());
    }
}

fn assert_overflow(errors: Vec<adze::errors::ParseError>) {
    assert_eq!(errors.len(), 1);
    assert!(matches!(
        errors[0].reason,
        adze::errors::ParseErrorReason::ConversionFailed(_)
    ));
    assert_eq!(errors[0].byte_span(), 0..3);
}

#[test]
fn generated_enum_keeps_the_selected_wrapper_for_identical_patterns() {
    use adze_example::fielded_cardinality_contract::shared_regex::{self, Choice};

    let expected = Choice::Prefixed((), ());
    assert_eq!(shared_regex::parse("!7").unwrap(), expected);
    assert_eq!(
        shared_regex::parse_document("!7")
            .unwrap()
            .ast::<Choice>()
            .unwrap(),
        expected
    );
    let document = shared_regex::parse_document("7").unwrap();
    assert!(document.diagnostics().is_empty());
    let expected = Choice::Number { n: 7 };
    assert_eq!(shared_regex::parse("7").unwrap(), expected);
    assert_eq!(document.ast::<Choice>().unwrap(), expected);
    let wrapper = kind_named(&document, "Choice")
        .child_by_field_name("value")
        .unwrap();
    assert_eq!(wrapper.child_count(), 1);
    assert_eq!(wrapper.child(0).unwrap().utf8_text().unwrap(), "7");
    let overflow = shared_regex::parse_document("256").unwrap();
    assert!(overflow.diagnostics().is_empty());
    let again = kind_named(&overflow, "Choice")
        .child_by_field_name("value")
        .unwrap();
    assert_eq!(again.grammar_id(), wrapper.grammar_id());
    for result in [overflow.ast::<Choice>(), shared_regex::parse("256")] {
        assert_overflow(result.unwrap_err());
    }
}

#[cfg(feature = "glr")]
#[test]
fn generated_enum_does_not_lose_its_literal_to_independent_ranked_fields() {
    use adze_example::fielded_cardinality_contract::shared_literal::{self, Choice, Root};
    let document = shared_literal::parse_document("xxx").unwrap();
    assert!(document.diagnostics().is_empty());
    let direct = shared_literal::parse("xxx").unwrap();
    assert_eq!(document.ast::<Root>().unwrap(), direct);
    let wrapper = kind_named(&document, "Choice")
        .child_by_field_name("value")
        .unwrap();
    assert_eq!(wrapper.byte_range(), 0..1);
    assert_eq!(wrapper.child(0).unwrap().utf8_text().unwrap(), "x");
    let kind = match direct.choice {
        Choice::A { .. } => "Choice_A_value",
        Choice::B { .. } => "Choice_B_value",
    };
    assert_eq!(wrapper.kind_name(), Some(kind));
    assert_eq!(kind_named(&document, "Low").byte_range(), 1..2);
    assert_eq!(kind_named(&document, "High").byte_range(), 2..3);
}

#[test]
fn generated_undelimited_vectors_agree_across_typed_and_document_views() {
    use adze_example::fielded_cardinality_contract::undelimited::{self, Payload};
    for (source, expected, text) in [
        ("[]", vec![], vec![]),
        ("[42]", vec![Payload::Number(42)], vec!["42"]),
        (
            "[9abc10]",
            vec![
                Payload::Number(9),
                Payload::Word("abc".into()),
                Payload::Number(10),
            ],
            vec!["9", "abc", "10"],
        ),
    ] {
        let direct = undelimited::parse(source).unwrap();
        assert_eq!(direct.items, expected, "{source}");
        let document = undelimited::parse_document(source).unwrap();
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.ast::<undelimited::List>().unwrap(), direct);
        let owner = kind_named(&document, "List");
        assert_eq!(edge_texts_with_field(&owner, "item"), text);
        assert_eq!(document.validate_fields_strict_at(owner.node_id()), Ok(()));
        let view = document
            .field_projection_view(owner.node_id(), &["item"])
            .unwrap();
        let typed = undelimited::syntax::List::try_cast(&document, owner.node_id())
            .unwrap()
            .unwrap();
        let items = typed.item();
        assert_eq!(
            items
                .iter()
                .map(|item| item.text().unwrap())
                .collect::<Vec<_>>(),
            text
        );
        assert_eq!(
            items.iter().map(SyntaxNode::node_id).collect::<Vec<_>>(),
            view.nodes("item")
                .map(|item| item.node_id())
                .collect::<Vec<_>>()
        );
    }
    let source = "[9abc256]";
    let document = undelimited::parse_document(source).unwrap();
    assert!(document.diagnostics().is_empty());
    for result in [
        undelimited::parse(source),
        document.ast::<undelimited::List>(),
    ] {
        let errors = result.unwrap_err();
        assert_eq!(errors.len(), 1);
        assert!(matches!(
            errors[0].reason,
            adze::errors::ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(errors[0].byte_span(), 5..8);
    }
}

fn node<'doc>(document: &'doc AdzeDocument, id: NodeId) -> AdzeNode<'doc> {
    document
        .tree()
        .node(id)
        .unwrap_or_else(|| panic!("node {id:?} exists"))
}

fn find<'doc>(
    document: &'doc AdzeDocument,
    predicate: impl Fn(&AdzeNode<'doc>) -> bool,
) -> AdzeNode<'doc> {
    (0..document.tree().node_count())
        .map(|index| node(document, NodeId::new(index)))
        .find(|candidate| predicate(candidate))
        .expect("expected node exists in the selected tree")
}

fn kind_named<'doc>(document: &'doc AdzeDocument, name: &str) -> AdzeNode<'doc> {
    find(document, |candidate| candidate.kind_name() == Some(name))
}

#[cfg(feature = "glr")]
#[test]
fn streaming_lists_with_one_field_name_keep_the_selected_conversion() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    use adze::document::ParseOutcome;
    use adze::errors::ParseErrorReason;
    use adze_example::fielded_cardinality_contract::list_alternatives::{self as lists, Root};

    assert_eq!(
        engine_dispatch_for_language(lists::language()),
        EngineDispatch::StreamingGlr
    );
    for (input, expected) in [
        (
            "a",
            Root::Words {
                words: vec!["a".into()],
            },
        ),
        (
            "a,b",
            Root::Words {
                words: vec!["a".into(), "b".into()],
            },
        ),
        ("1", Root::Numbers { numbers: vec![1] }),
        (
            "1,2",
            Root::Numbers {
                numbers: vec![1, 2],
            },
        ),
    ] {
        let document = lists::parse_document(input).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        let owner = kind_named(&document, "Root");
        let values: Vec<_> = input.split(',').collect();
        assert_eq!(edge_texts_with_field(&owner, "value"), values);
        let view = document
            .field_projection_view(owner.node_id(), &["value"])
            .unwrap();
        assert_eq!(
            view.nodes("value")
                .map(|item| node(&document, item.node_id()).utf8_text().unwrap())
                .collect::<Vec<_>>(),
            values
        );
        assert_eq!(lists::parse(input).unwrap(), expected);
        assert_eq!(document.ast::<Root>().unwrap(), expected);
    }

    let empty = lists::parse_document("").unwrap();
    assert_eq!(empty.outcome(), ParseOutcome::Complete);
    let selected = lists::parse("").unwrap();
    assert_eq!(empty.ast::<Root>().unwrap(), selected);
    match selected {
        Root::Words { words } => assert!(words.is_empty()),
        Root::Numbers { numbers } => assert!(numbers.is_empty()),
    }

    let overflow = lists::parse_document("1,256").unwrap();
    assert_eq!(overflow.outcome(), ParseOutcome::Complete);
    for errors in [
        lists::parse("1,256").unwrap_err(),
        overflow.ast::<Root>().unwrap_err(),
    ] {
        assert_eq!(errors.len(), 1);
        assert!(matches!(
            errors[0].reason,
            ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(errors[0].start..errors[0].end, 2..5);
    }
}

/// Public grammar identity of a non-terminal kind, resolved by its declared
/// rule name (the annotation surface), never from generated field facts.
fn owner_id(document: &AdzeDocument, name: &str) -> SymbolId {
    document
        .language()
        .symbols()
        .iter()
        .find(|kind| kind.name() == name && !kind.is_terminal())
        .unwrap_or_else(|| panic!("kind {name} is registered"))
        .symbol_id()
}

fn fact(document: &AdzeDocument, owner: SymbolId, field: &str) -> adze::document::FieldSemantics {
    document
        .language()
        .checked_field_semantics(owner, field)
        .unwrap_or_else(|error| panic!("schema available for {owner:?}.{field}: {error:?}"))
        .unwrap_or_else(|| panic!("{owner:?}.{field} is transported"))
        .clone()
}

fn edge_texts_with_field<'doc>(node: &AdzeNode<'doc>, field: &str) -> Vec<&'doc str> {
    node.child_edges()
        .filter(|edge| edge.field_name() == Some(field))
        .filter_map(|edge| edge.child())
        .map(|child| child.utf8_text().unwrap_or_else(|_| panic!("utf8 child")))
        .collect()
}

/// Descendant `Payload` kinds of one owner, in source (preorder) order.
fn payload_texts<'doc>(owner: AdzeNode<'doc>) -> Vec<&'doc str> {
    owner
        .child_edges()
        .filter_map(|edge| edge.child())
        .flat_map(|child| {
            let mut texts = Vec::new();
            let mut stack = vec![child];
            while let Some(current) = stack.pop() {
                if current.kind_name() == Some("Payload") {
                    texts.push(
                        current
                            .utf8_text()
                            .unwrap_or_else(|_| panic!("utf8 payload")),
                    );
                    continue;
                }
                let mut children: Vec<_> = current
                    .child_edges()
                    .filter_map(|edge| edge.child())
                    .collect();
                children.reverse();
                stack.extend(children);
            }
            texts
        })
        .collect()
}

#[test]
fn test_generated_document_transports_mandatory_and_optional_singular_fields() {
    let document = cardinality::parse_document("(1)[7]{}").expect("parse");
    assert_eq!(document.metadata().error_count, 0);
    assert_eq!(
        document.language().field_schema_availability(),
        FieldSchemaAvailability::Generated {
            format_version: 1,
            schema_revision: 1
        }
    );
    assert!(cardinality::LANGUAGE_DESCRIPTOR.validate().is_ok());
    assert_eq!(document.validate_fields(), Ok(()));

    let document_kind = owner_id(&document, "Document");
    let document_node = kind_named(&document, "Document");
    let pair = kind_named(&document, "Pair");
    let content = kind_named(&document, "Content");
    let list = kind_named(&document, "List");

    // Every root field is mandatory and singular, and its transported target is
    // the actual child kind the parser selected.
    for (field, child) in [("pair", &pair), ("content", &content), ("list", &list)] {
        let semantics = fact(&document, document_kind, field);
        assert!(semantics.required, "Document.{field} is mandatory");
        assert!(!semantics.multiple, "Document.{field} is singular");
        assert_eq!(
            semantics.target_kinds,
            vec![child.grammar_id()],
            "Document.{field} targets the selected {field} kind"
        );
        assert_eq!(
            edge_texts_with_field(&document_node, field),
            vec![child.utf8_text().unwrap()]
        );
    }

    // Mandatory first item is singular; optional second item stays optional and
    // targets the word token that actually appears.
    let pair_kind = owner_id(&document, "Pair");
    let first = fact(&document, pair_kind, "first");
    assert!(first.required, "Pair.first is mandatory");
    assert!(!first.multiple, "Pair.first is singular");
    assert_eq!(first.target_kinds.len(), 1);

    let second = fact(&document, pair_kind, "second");
    assert!(!second.required, "Pair.second is optional");
    assert!(!second.multiple, "Pair.second is singular");
    assert_eq!(second.target_kinds.len(), 1);

    // Absent optional: no edge carries the field.
    let without = cardinality::parse_document("(1)[7]{}").expect("parse absent");
    let absent_pair = kind_named(&without, "Pair");
    assert_eq!(
        edge_texts_with_field(&absent_pair, "second"),
        Vec::<&str>::new()
    );

    // Present optional: exactly the observed word token.
    let with = cardinality::parse_document("(1x)[7]{}").expect("parse present");
    let present_pair = kind_named(&with, "Pair");
    assert_eq!(edge_texts_with_field(&present_pair, "second"), vec!["x"]);
    let word_child = present_pair
        .child_edges()
        .find(|edge| edge.field_name() == Some("second"))
        .and_then(|edge| edge.child())
        .expect("present optional child");
    assert_eq!(
        fact(&with, pair_kind, "second").target_kinds,
        vec![word_child.grammar_id()],
        "Pair.second targets the selected word token"
    );
}

#[test]
fn test_generated_typed_cst_accessors_project_exact_children() {
    let document = cardinality::parse_document("(1x)[7]{7,8}").expect("parse");
    assert_eq!(document.metadata().error_count, 0);

    let root = cardinality::syntax::source_file(&document).expect("source_file wrapper");
    let document_node = root.child(0).expect("document child");
    let typed = cardinality::syntax::Document::cast(&document, document_node.node_id())
        .expect("Document wrapper casts");

    let pair = typed.pair().expect("pair accessor");
    assert_eq!(pair.text(), Some("(1x)"));
    assert_eq!(pair.first().and_then(|token| token.text()), Some("1"));
    assert_eq!(pair.second().and_then(|token| token.text()), Some("x"));

    let content = typed.content().expect("content accessor");
    assert_eq!(content.value().map(|value| value.text()), Some(Some("7")));

    let list = typed.list().expect("list accessor");
    assert_eq!(list.text(), Some("{7,8}"));

    let absent = cardinality::parse_document("(1)[7]{}").expect("parse absent");
    let absent_document = cardinality::syntax::Document::cast(
        &absent,
        cardinality::syntax::source_file(&absent)
            .unwrap()
            .child(0)
            .unwrap()
            .node_id(),
    )
    .expect("Document wrapper casts");
    assert!(
        absent_document
            .pair()
            .expect("pair accessor")
            .second()
            .is_none(),
        "absent optional field has no typed accessor value"
    );
}

#[test]
fn test_generated_repeated_field_keeps_zero_one_and_several_children_in_order() {
    for (source, expected, ranges) in [
        ("(1)[7]{}", vec!["7"], vec![]),
        ("(1)[7]{8}", vec!["7", "8"], std::iter::once(7..8).collect()),
        ("(1)[7]{8,9}", vec!["7", "8", "9"], vec![7..8, 9..10]),
        (
            "(1)[7]{8,9,10}",
            vec!["7", "8", "9", "10"],
            vec![7..8, 9..10, 11..13],
        ),
        (
            "(1)[7]{8, x,
10}",
            vec!["7", "8", "x", "10"],
            vec![7..8, 10..11, 13..15],
        ),
    ] {
        let document = cardinality::parse_document(source).expect("parse");
        assert_eq!(document.metadata().error_count, 0, "{source}");
        let list = kind_named(&document, "List");
        let typed = cardinality::syntax::List::try_cast(&document, list.node_id())
            .expect("complete projection")
            .expect("List");
        let view = document
            .field_projection_view(list.node_id(), &["item"])
            .unwrap();
        let items = typed.item();
        let ids: Vec<_> = items.iter().map(SyntaxNode::node_id).collect();
        let edges: Vec<_> = list
            .child_edges()
            .filter(|e| e.field_name() == Some("item"))
            .map(|e| e.child().unwrap().node_id())
            .collect();
        assert_eq!(ids, edges, "{source}");
        assert_eq!(
            ids,
            view.nodes("item")
                .map(|item| item.node_id())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            items
                .iter()
                .map(|item| item.text().unwrap())
                .collect::<Vec<_>>(),
            &expected[1..]
        );
        assert_eq!(
            items
                .iter()
                .map(|item| item.byte_range().unwrap())
                .collect::<Vec<_>>(),
            ranges
        );
        for (item, range) in items.iter().zip(&ranges) {
            assert_eq!(
                item.point_range(),
                Some(adze::document::PointRange::from_byte_range(
                    source,
                    range.clone()
                ))
            );
        }
        assert_eq!(edge_texts_with_field(&list, "_close"), ["}"]);
        assert_eq!(document.validate_children(), Ok(()));
        assert_eq!(document.validate_fields_strict_at(list.node_id()), Ok(()));
        let ast: cardinality::Document = document.ast().expect("whole document AST");
        assert_eq!(ast, cardinality::parse(source).expect("direct AST"));
        let extracted = document
            .ast_from_node::<cardinality::List>(list.node_id())
            .unwrap()
            .into_value();
        assert_eq!(ast.list, extracted);
        let actual: Vec<_> = extracted
            .items
            .into_iter()
            .map(|payload| match payload {
                cardinality::Payload::Number { value } => value.to_string(),
                cardinality::Payload::Word { value } => value,
            })
            .collect();
        assert_eq!(actual, &expected[1..]);
        let payloads = payload_texts(kind_named(&document, "Document"));
        assert_eq!(
            payloads, expected,
            "selected Payload kinds in order for {source}"
        );
        assert_eq!(
            document.validate_fields(),
            Ok(()),
            "grant validation accepts {source}"
        );
    }
}

#[test]
fn test_generated_content_field_targets_its_declared_payload_kind() {
    let document = cardinality::parse_document("(1)[7]{}").expect("parse");
    let content = kind_named(&document, "Content");
    let value_child = content
        .child_edges()
        .find(|edge| edge.field_name() == Some("value"))
        .and_then(|edge| edge.child())
        .expect("content value child");
    assert_eq!(value_child.kind_name(), Some("Payload"));
    let semantics = fact(&document, owner_id(&document, "Content"), "value");
    assert!(semantics.required);
    assert!(!semantics.multiple);
    assert_eq!(semantics.target_kinds, vec![value_child.grammar_id()]);
}

#[test]
fn test_repeated_field_is_transported_as_multiple_element_targets() {
    let document = cardinality::parse_document("(1)[7]{8,9}").expect("parse");
    assert_eq!(document.metadata().error_count, 0);
    let list = kind_named(&document, "List");
    let element = find(&document, |candidate| {
        candidate.kind_name() == Some("Payload") && candidate.utf8_text().ok() == Some("8")
    });
    let semantics = fact(&document, owner_id(&document, "List"), "item");
    assert!(
        semantics.multiple,
        "List.item is declared as a Vec, so it admits multiple children: {semantics:?}"
    );
    assert!(!semantics.required, "zero-or-more repeat is optional");
    assert_eq!(
        semantics.target_kinds,
        vec![element.grammar_id()],
        "List.item targets the element kind, not an internal container"
    );
    assert_eq!(
        edge_texts_with_field(&list, "item"),
        vec!["8", "9"],
        "List.item carries every repeated child in source order"
    );
}

#[test]
fn test_same_named_field_across_alternatives_keeps_every_target_kind() {
    let number = cardinality::parse_document("(1)[7]{}").expect("parse");
    let number_payload = find(&number, |candidate| {
        candidate.kind_name() == Some("Payload")
    });
    let number_token = find(&number, |candidate| {
        candidate.utf8_text().ok() == Some("7") && candidate.child_count() == 0
    });
    assert_eq!(
        number_payload
            .child_edges()
            .filter_map(|edge| edge.field_name())
            .collect::<Vec<_>>(),
        vec!["value"],
        "Payload alternative binds field `value`"
    );

    let word = cardinality::parse_document("(1)[x]{}").expect("parse");
    let word_token = find(&word, |candidate| {
        candidate.utf8_text().ok() == Some("x") && candidate.child_count() == 0
    });

    for (document, token, is_number) in [(&number, number_token, true), (&word, word_token, false)]
    {
        let payload = kind_named(document, "Payload");
        let view = document
            .field_projection_view(payload.node_id(), &["value"])
            .unwrap();
        let projected: Vec<_> = view.nodes("value").map(|target| target.node_id()).collect();
        assert_eq!(projected, [token.node_id()]);
        let typed = cardinality::syntax::Payload::try_cast(document, payload.node_id())
            .expect("checked field projection")
            .expect("selected Payload");
        assert_eq!(
            typed.value_d().map(|child| child.node_id()),
            is_number.then_some(token.node_id())
        );
        assert_eq!(
            typed.value_a_z().map(|child| child.node_id()),
            (!is_number).then_some(token.node_id())
        );
        assert_eq!(
            payload.child_by_field_name("value").unwrap().node_id(),
            token.node_id()
        );
    }

    // Both extraction routes must choose the selected named variant and
    // apply its transform. The variants have identical field names and arity.
    for (source, document, expected) in [
        (
            "(1)[7]{}",
            &number,
            cardinality::Payload::Number { value: 7 },
        ),
        (
            "(1)[x]{}",
            &word,
            cardinality::Payload::Word { value: "x".into() },
        ),
    ] {
        let ast: cardinality::Document = document.ast().expect("document AST");
        assert_eq!(ast.content.value, expected);
        assert_eq!(cardinality::parse(source).expect("direct AST"), ast);
    }

    let semantics = fact(&number, owner_id(&number, "Payload"), "value");
    assert!(
        semantics.required,
        "every Payload alternative binds `value`"
    );
    assert!(!semantics.multiple, "`value` occurs once per alternative");
    assert_eq!(
        semantics.target_kinds,
        vec![number_token.grammar_id(), word_token.grammar_id()],
        "both alternative target kinds are transported"
    );
}

#[test]
fn test_mandatory_plus_optional_binding_in_one_alternative_stays_required_over_both_kinds() {
    let document = repeated_binding::parse_document("(1x)").expect("parse");
    assert_eq!(
        document.metadata().error_count,
        0,
        "mandatory-plus-optional alternative parses: {:?}",
        document
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>()
    );
    let root = kind_named(&document, "Root");
    assert_eq!(
        edge_texts_with_field(&root, "item"),
        vec!["1", "x"],
        "both occurrences are bound to field `item` in source order"
    );

    let number = find(&document, |candidate| {
        candidate.utf8_text().ok() == Some("1") && candidate.child_count() == 0
    });
    let word = find(&document, |candidate| {
        candidate.utf8_text().ok() == Some("x") && candidate.child_count() == 0
    });
    let semantics = fact(&document, owner_id(&document, "Root"), "item");
    assert!(
        semantics.required,
        "a mandatory occurrence guarantees presence even with an optional one: {semantics:?}"
    );
    assert!(
        semantics.multiple,
        "two bindings in one alternative admit multiple children: {semantics:?}"
    );
    assert_eq!(
        semantics.target_kinds,
        vec![number.grammar_id(), word.grammar_id()],
        "both bound target kinds are transported"
    );
}
