#[adze::grammar("occurrence_nullable_baseline")]
pub mod nullable {
    use adze::Spanned;

    #[adze::language]
    #[derive(Debug)]
    pub struct NumberList {
        #[adze::delimited(
            #[adze::leaf(text = ",")]
            ()
        )]
        #[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())]
        pub numbers: Spanned<Vec<Spanned<Option<i32>>>>,
        #[adze::skip(123)]
        pub metadata: u32,
    }

    #[adze::extra]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

pub mod ir_repeat {
    const GRAMMAR_NAME: &str = "occurrence_ir_repeat_baseline";
    include!(concat!(env!("OUT_DIR"), "/ir_repeat.rs"));
}

pub mod ir_repeat_one {
    const GRAMMAR_NAME: &str = "occurrence_ir_repeat_one_baseline";
    include!(concat!(env!("OUT_DIR"), "/ir_repeat_one.rs"));
}

pub mod ir_repeat_optional {
    const GRAMMAR_NAME: &str = "occurrence_ir_repeat_optional_baseline";
    include!(concat!(env!("OUT_DIR"), "/ir_repeat_optional.rs"));
}

#[cfg(test)]
mod tests {
    use super::{ir_repeat, ir_repeat_one, ir_repeat_optional, nullable};
    use adze::document::{AdzeDocument, NodeId, ParseOutcome, SyntaxNode};
    use adze::generated_identity::NativeLanguageIdentityV1;
    use adze::generated_schema::GeneratedLanguageDescriptorV2;
    use serde_json::{Value, json};

    type ExpectedItem = (Option<i32>, (usize, usize));

    fn assert_complete(document: &AdzeDocument, source: &str) {
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.metadata().error_count, 0);
        assert_eq!(document.tree().root().byte_range(), 0..source.len());
    }

    fn number_values(value: &nullable::NumberList) -> Vec<ExpectedItem> {
        value
            .numbers
            .value
            .iter()
            .map(|item| (item.value, item.span))
            .collect()
    }

    #[test]
    fn test_explicit_ir_zero_one_several_values_and_spans() {
        let cases: &[(&str, &[(&str, (usize, usize))])] = &[
            ("[]", &[]),
            ("[a]", &[("a", (1, 2))]),
            ("[abc]", &[("a", (1, 2)), ("b", (2, 3)), ("c", (3, 4))]),
        ];
        for (source, expected) in cases {
            let document = ir_repeat::parse_document(source).expect("valid explicit IR input");
            assert_complete(&document, source);
            // The declared letter identity is the independent lexical oracle.
            // This neither calls field projection nor assigns target NodeIds.
            let actual: Vec<_> = (0..document.tree().node_count())
                .map(|index| document.tree().node(NodeId::new(index)).unwrap())
                .filter(|node| node.grammar_id().0 == 1)
                .map(|node| {
                    let bytes = node.byte_range();
                    let points = node.point_range();
                    assert_eq!((points.start.row, points.end.row), (0, 0));
                    assert_eq!(points.start.column as usize, bytes.start);
                    assert_eq!(points.end.column as usize, bytes.end);
                    (node.utf8_text().unwrap(), (bytes.start, bytes.end))
                })
                .collect();
            assert_eq!(actual.as_slice(), *expected, "{source:?}");
        }
    }

    #[test]
    fn test_repeat_projection_zero_one_several_node_ids_order_and_ranges() {
        // Independent oracle: item nodes (grammar 11) found by scanning the
        // physical tree, with their literal texts and byte ranges. The
        // projection must return exactly those NodeIds, in source order.
        for source in ["[]", "[a]", "[abc]"] {
            let document = ir_repeat::parse_document(source).expect("valid explicit IR input");
            assert_complete(&document, source);
            let expected: Vec<_> = (0..document.tree().node_count())
                .map(|index| document.tree().node(NodeId::new(index)).unwrap())
                .filter(|node| node.grammar_id().0 == 11)
                .map(|node| {
                    (
                        node.node_id(),
                        node.utf8_text().unwrap().to_owned(),
                        node.byte_range(),
                    )
                })
                .collect();
            let root = document.tree().root().node_id();
            assert_eq!(document.validate_fields_strict_at(root), Ok(()));
            let view = document
                .field_projection_view(root, &["items"])
                .expect("repeat owner must have a checked projection");
            let actual: Vec<_> = view
                .nodes("items")
                .map(|target| {
                    let node = document.tree().node(target.node_id()).unwrap();
                    // Opaque named target: the item node itself, never its
                    // letter child (grammar 1).
                    assert_eq!(node.grammar_id().0, 11);
                    (
                        target.node_id(),
                        node.utf8_text().unwrap().to_owned(),
                        node.byte_range(),
                    )
                })
                .collect();
            assert_eq!(actual, expected, "{source:?}");
            if source == "[]" {
                // Zero repeat occurrences: no target and no zero-width
                // Empty/None occurrence is fabricated.
                assert!(actual.is_empty());
            }
        }
        // The nullable None distinction stays with the annotated path: a
        // trailing None is a real zero-width occurrence there, unlike the
        // empty repeat above which yields no occurrence at all.
        let direct = nullable::parse("1,").expect("retained nullable typed input");
        assert_eq!(number_values(&direct), [(Some(1), (0, 1)), (None, (2, 2))]);
    }

    #[test]
    fn test_repeat_one_values_and_spans_match_physical_letters() {
        // Independent oracle: the declared letter identity (grammar 1) with
        // literal texts and byte ranges, without calling field projection.
        let cases: &[(&str, &[(&str, (usize, usize))])] = &[
            ("[a]", &[("a", (1, 2))]),
            ("[abc]", &[("a", (1, 2)), ("b", (2, 3)), ("c", (3, 4))]),
        ];
        for (source, expected) in cases {
            let document = ir_repeat_one::parse_document(source).expect("valid explicit IR input");
            assert_complete(&document, source);
            let actual: Vec<_> = (0..document.tree().node_count())
                .map(|index| document.tree().node(NodeId::new(index)).unwrap())
                .filter(|node| node.grammar_id().0 == 1)
                .map(|node| {
                    let bytes = node.byte_range();
                    let points = node.point_range();
                    assert_eq!((points.start.row, points.end.row), (0, 0));
                    assert_eq!(points.start.column as usize, bytes.start);
                    assert_eq!(points.end.column as usize, bytes.end);
                    (node.utf8_text().unwrap(), (bytes.start, bytes.end))
                })
                .collect();
            assert_eq!(actual.as_slice(), *expected, "{source:?}");
        }
    }

    #[test]
    fn test_repeat_one_projection_one_several_node_ids_order_and_ranges() {
        // Independent oracle: item nodes (grammar 11) found by scanning the
        // physical tree, with their literal texts and byte ranges. The
        // projection must return exactly those NodeIds, in source order.
        // The base alternative holds exactly one item, so one target is the
        // minimum; zero stays impossible.
        for source in ["[a]", "[abc]"] {
            let document = ir_repeat_one::parse_document(source).expect("valid explicit IR input");
            assert_complete(&document, source);
            let expected: Vec<_> = (0..document.tree().node_count())
                .map(|index| document.tree().node(NodeId::new(index)).unwrap())
                .filter(|node| node.grammar_id().0 == 11)
                .map(|node| {
                    (
                        node.node_id(),
                        node.utf8_text().unwrap().to_owned(),
                        node.byte_range(),
                    )
                })
                .collect();
            assert!(!expected.is_empty(), "one/several inputs hold items");
            let root = document.tree().root().node_id();
            assert_eq!(document.validate_fields_strict_at(root), Ok(()));
            let view = document
                .field_projection_view(root, &["items"])
                .expect("repeat-one owner must have a checked projection");
            let actual: Vec<_> = view
                .nodes("items")
                .map(|target| {
                    let node = document.tree().node(target.node_id()).unwrap();
                    // Opaque named target: the item node itself, never its
                    // letter child (grammar 1).
                    assert_eq!(node.grammar_id().0, 11);
                    (
                        target.node_id(),
                        node.utf8_text().unwrap().to_owned(),
                        node.byte_range(),
                    )
                })
                .collect();
            assert_eq!(actual, expected, "{source:?}");
        }
        // Zero occurrences are impossible for `OneOrMore`: the empty input
        // cannot parse Complete, and a failed document reports explicit
        // Incomplete instead of a silent empty projection.
        let failed =
            ir_repeat_one::parse_document("[]").expect("a failed parse still yields a document");
        assert_ne!(failed.outcome(), ParseOutcome::Complete);
        assert!(!failed.diagnostics().is_empty());
        let owner = failed.tree().root().node_id();
        assert!(failed.validate_fields_strict_at(owner).is_err());
        assert!(failed.field_projection_view(owner, &["items"]).is_err());
    }

    #[test]
    fn test_nullable_values_and_spans_match_retained_independent_cases() {
        let cases: &[(&str, &[ExpectedItem])] = &[
            ("", &[]),
            ("1", &[(Some(1), (0, 1))]),
            ("1, 2", &[(Some(1), (0, 1)), (Some(2), (3, 4))]),
            ("1,", &[(Some(1), (0, 1)), (None, (2, 2))]),
            (
                "1,, 2",
                &[(Some(1), (0, 1)), (None, (2, 2)), (Some(2), (4, 5))],
            ),
            (
                "1,, 2,",
                &[
                    (Some(1), (0, 1)),
                    (None, (2, 2)),
                    (Some(2), (4, 5)),
                    (None, (6, 6)),
                ],
            ),
        ];
        for (source, expected) in cases {
            let direct = nullable::parse(source).expect("retained nullable typed input");
            assert_eq!(number_values(&direct).as_slice(), *expected, "{source:?}");
            assert_eq!(direct.numbers.span, (0, source.len()));
            assert_eq!(direct.metadata, 123);

            let document = nullable::parse_document(source).expect("nullable document input");
            assert_complete(&document, source);
            let projected: nullable::NumberList = document.ast().expect("nullable AST projection");
            assert_eq!(
                number_values(&projected).as_slice(),
                *expected,
                "{source:?}"
            );
            assert_eq!(projected.numbers.span, (0, source.len()));
            assert_eq!(projected.metadata, 123);
        }
    }

    #[test]
    fn test_generated_mixed_repeat_and_optional_projection_and_typed_cst() {
        // One real generated grammar whose single owner carries both a fielded
        // repetition and a sibling fielded optional. The projection program is
        // the generated transport; the typed CST consumes the same checked
        // view. The independent oracle is the declared item/note grammar
        // identity plus literal text and byte range.
        type Expected = (String, usize, usize);
        let cases: &[(&str, &[Expected], Option<Expected>)] = &[
            ("[]", &[], None),
            ("[!?]", &[], Some(("!?".to_owned(), 1, 3))),
            ("[a]", &[("a".to_owned(), 1, 2)], None),
            (
                "[a!?]",
                &[("a".to_owned(), 1, 2)],
                Some(("!?".to_owned(), 2, 4)),
            ),
            (
                "[abc!?]",
                &[
                    ("a".to_owned(), 1, 2),
                    ("b".to_owned(), 2, 3),
                    ("c".to_owned(), 3, 4),
                ],
                Some(("!?".to_owned(), 4, 6)),
            ),
        ];
        for (source, expected_items, expected_note) in cases {
            let document = ir_repeat_optional::parse_document(source)
                .expect("the generated grammar accepts its own language");
            assert_complete(&document, source);
            let root = document.tree().root().node_id();
            assert_eq!(
                document.validate_fields_strict_at(root),
                Ok(()),
                "{source:?}"
            );
            let record = |id: NodeId| -> Expected {
                let node = document.tree().node(id).expect("document-local target");
                let range = node.byte_range();
                (node.utf8_text().unwrap().to_owned(), range.start, range.end)
            };
            let physical = |grammar_id: u16| -> Vec<NodeId> {
                (0..document.tree().node_count())
                    .map(NodeId::new)
                    .filter(|id| {
                        document
                            .tree()
                            .node(*id)
                            .is_some_and(|node| node.grammar_id().0 == grammar_id)
                    })
                    .collect()
            };
            let view = document
                .field_projection_view(root, &["items", "note"])
                .expect("generated mixed owner keeps a checked projection");
            let projected_items: Vec<NodeId> =
                view.nodes("items").map(|target| target.node_id()).collect();
            assert_eq!(projected_items, physical(11), "{source:?}");
            let projected_item_facts: Vec<Expected> =
                projected_items.iter().map(|id| record(*id)).collect();
            assert_eq!(
                projected_item_facts.as_slice(),
                *expected_items,
                "{source:?}"
            );
            let projected_notes: Vec<NodeId> =
                view.nodes("note").map(|target| target.node_id()).collect();
            assert_eq!(projected_notes, physical(12), "{source:?}");
            let projected_note_fact = projected_notes.first().map(|id| record(*id));
            assert_eq!(
                projected_note_fact.as_ref(),
                expected_note.as_ref(),
                "{source:?}"
            );

            // The typed CST resolves the same document-local targets through
            // the same checked projection authority.
            let typed = ir_repeat_optional::syntax::source_file(&document)
                .expect("checked typed root for the generated owner");
            let typed_items: Vec<(NodeId, Expected)> = typed
                .items()
                .into_iter()
                .map(|item| (item.node_id(), record(item.node_id())))
                .collect();
            let expected_typed: Vec<(NodeId, Expected)> = projected_items
                .iter()
                .zip(projected_item_facts.iter().cloned())
                .map(|(id, fact)| (*id, fact))
                .collect();
            assert_eq!(typed_items, expected_typed, "{source:?}");
            let typed_note = typed
                .note()
                .map(|note| (note.node_id(), record(note.node_id())));
            let expected_typed_note = projected_notes
                .first()
                .zip(projected_note_fact)
                .map(|(id, fact)| (*id, fact));
            assert_eq!(typed_note, expected_typed_note, "{source:?}");
        }
    }

    fn physical_record(case: &str, source: &str, document: &AdzeDocument) -> Value {
        let tree = document.tree();
        let nodes: Vec<_> = (0..tree.node_count())
            .map(|index| {
                let node = tree.node(NodeId::new(index)).unwrap();
                let bytes = node.byte_range();
                let points = node.point_range();
                let edges: Vec<_> = node
                    .child_edges()
                    .map(|edge| {
                        json!({
                            "parent": edge.parent_id().as_usize(),
                            "child": edge.child_id().as_usize(),
                            "child_index": edge.child_index(),
                            "field_id": edge.field_id().map(|id| id.get()),
                            "field_name": edge.field_name(),
                        })
                    })
                    .collect();
                json!({
                    "id": node.node_id().as_usize(),
                    "parent": node.parent_id().map(|id| id.as_usize()),
                    "child_index": node.child_index(),
                    "grammar_id": node.grammar_id().0,
                    "visible_id": node.kind_id().0,
                    "grammar_name": node.grammar_name(),
                    "visible_name": node.kind_name(),
                    "alias_id": node.record().alias_symbol_id().map(|id| id.0),
                    "text": node.utf8_text().unwrap(),
                    "bytes": [bytes.start, bytes.end],
                    "points": [
                        [points.start.row, points.start.column],
                        [points.end.row, points.end.column],
                    ],
                    "flags": {
                        "named": node.is_named(), "visible": node.is_visible(),
                        "terminal": node.is_terminal(), "extra": node.is_extra(),
                        "error": node.is_error(), "missing": node.is_missing(),
                        "has_error": node.has_error(),
                    },
                    "edges": edges,
                })
            })
            .collect();
        json!({
            "case": case, "source": source,
            "root": tree.root().node_id().as_usize(),
            "outcome": document.outcome().as_str(),
            "error_count": document.metadata().error_count,
            "diagnostic_count": document.diagnostics().len(),
            "nodes": nodes,
        })
    }

    fn descriptor_record(
        descriptor: &'static GeneratedLanguageDescriptorV2,
        identity: &NativeLanguageIdentityV1,
    ) -> Value {
        let table = identity.decode_for(descriptor.language).unwrap();
        let dispatch = adze::__private::engine_dispatch_for_table(descriptor.language, &table);
        assert_eq!(dispatch, adze::__private::EngineDispatch::DeterministicLr);
        let facts: Vec<_> = descriptor
            .field_schema
            .facts
            .iter()
            .map(|fact| {
                json!({
                    "owner": fact.owner, "name": fact.name,
                    "required": fact.required, "multiple": fact.multiple,
                    "targets": fact.targets,
                })
            })
            .collect();
        let projection = descriptor.field_projection.map(|program| {
            let owners: Vec<_> = program
                .owners
                .iter()
                .map(|owner| {
                    let alternatives: Vec<_> = owner
                        .alternatives
                        .iter()
                        .map(|alternative| {
                            let fields: Vec<_> = alternative
                                .fields
                                .iter()
                                .map(|field| {
                                    json!({
                                        "name": field.name, "position": field.position,
                                        "target": field.target,
                                        "optional": field.optional.map(|optional| json!({
                                            "helper": optional.helper,
                                            "present": optional.present_alternative,
                                            "empty": optional.empty_alternative,
                                        })),
                                        "repeat": field.repeat.map(|repeat| json!({
                                            "helper": repeat.helper,
                                            "recursive": repeat.recursive_alternative,
                                            "empty": repeat.empty_alternative,
                                        })),
                                        "transparent": field.transparent.map(|transparent| json!({
                                            "helper": transparent.helper,
                                            "position": transparent.position,
                                        })),
                                    })
                                })
                                .collect();
                            json!({"rhs": alternative.rhs, "fields": fields})
                        })
                        .collect();
                    json!({"owner": owner.owner, "alternatives": alternatives})
                })
                .collect();
            json!({
                "format": program.format_version,
                "revision": program.projection_revision,
                "owners": owners,
            })
        });
        let rules: Vec<_> = table
            .rules
            .iter()
            .enumerate()
            .map(|(rule_id, rule)| {
                json!({"rule_id": rule_id, "lhs": rule.lhs.0, "rhs_len": rule.rhs_len})
            })
            .collect();
        let metadata: Vec<_> = table
            .grammar
            .production_ids
            .iter()
            .map(|(rule, production)| [rule.0, production.0])
            .collect();
        json!({
            "route": format!("{dispatch:?}"),
            "public_symbols": descriptor.field_schema.public_symbols,
            "field_names": descriptor.field_schema.field_names,
            "schema_revision": descriptor.field_schema.schema_revision,
            "facts": facts, "projection": projection,
            "decoded_rules": rules, "rule_to_production": metadata,
        })
    }

    #[test]
    fn test_record_physical_origins_without_assigning_expected_node_ids() {
        // Recording is separate from the literal value/range assertions above.
        // These are actual records for later review, not an expected-ID oracle.
        let mut cases = Vec::new();
        for source in ["[]", "[a]", "[abc]"] {
            let document = ir_repeat::parse_document(source).unwrap();
            cases.push(physical_record("explicit_ir_repeat", source, &document));
        }
        for source in ["[a]", "[abc]"] {
            let document = ir_repeat_one::parse_document(source).unwrap();
            cases.push(physical_record("explicit_ir_repeat_one", source, &document));
        }
        for source in ["", "1", "1, 2", "1,", "1,, 2", "1,, 2,"] {
            let document = nullable::parse_document(source).unwrap();
            cases.push(physical_record("annotated_nullable", source, &document));
        }
        for source in ["[]", "[a!?]", "[abc!?]"] {
            let document = ir_repeat_optional::parse_document(source).unwrap();
            cases.push(physical_record(
                "generated_repeat_optional",
                source,
                &document,
            ));
        }
        let origin_inputs: Value = serde_json::from_str(include_str!(concat!(
            env!("OUT_DIR"),
            "/origin-inputs.json"
        )))
        .unwrap();
        let manifest = json!({
            "schema": "adze.test.physical-origin.v1",
            "recording_only": true,
            "origin_inputs": origin_inputs,
            "explicit_ir_descriptor": descriptor_record(
                &ir_repeat::LANGUAGE_DESCRIPTOR_V2, &ir_repeat::START_IDENTITY,
            ),
            "repeat_one_descriptor": descriptor_record(
                &ir_repeat_one::LANGUAGE_DESCRIPTOR_V2,
                &ir_repeat_one::START_IDENTITY,
            ),
            "repeat_optional_descriptor": descriptor_record(
                &ir_repeat_optional::LANGUAGE_DESCRIPTOR_V2,
                &ir_repeat_optional::START_IDENTITY,
            ),
            "annotated_descriptor": descriptor_record(
                &nullable::LANGUAGE_DESCRIPTOR_V2, &nullable::START_IDENTITY,
            ),
            "cases": cases,
        });
        let path = std::env::var_os("ADZE_OCCURRENCE_MANIFEST")
            .expect("the controller provides an isolated recording path");
        let mut bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        bytes.push(b'\n');
        std::fs::write(path, bytes).unwrap();
    }
}
