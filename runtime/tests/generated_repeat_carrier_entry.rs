//! Generated-transport witness for left-recursion-split repeat carriers (#1472).
//!
//! `GrammarOptimizer` rewrites a normalized repeat carrier
//! `H -> H item | base` into an entry helper plus a self-recursive loop helper,
//! and `example/build.rs` generates this parser from the already-optimized
//! grammar. The owner's prepared slot therefore names the **entry** helper
//! while the retained carrier ordinals index the **loop** helper's rule list.
//!
//! `GeneratedRepeatCarrier` must transport both identities. The independent
//! oracle below is the declared grammar surface (the `letter` and `note` kind
//! names) plus literal byte spans; nothing is copied out of the generated
//! projection metadata.

#![cfg(feature = "pure-rust")]

use adze::document::{AdzeDocument, NodeId, ParseOutcome, SyntaxNode};
use adze::generated_schema::{
    GeneratedFieldOccurrence, GeneratedFieldProjectionV1, GeneratedLanguageDescriptorV2,
    GeneratedOwnerAlternative, GeneratedOwnerProjection, GeneratedRepeatCarrier,
    GeneratedSchemaError,
};
use adze_example::fielded_repeat_left_recursion_contract::grammar as split;
use adze_ir::SymbolId;

#[cfg(feature = "query")]
#[path = "generated_repeat_carrier_entry/checked_queries.rs"]
mod checked_queries;

type Expected = (String, usize, usize);
/// Declared literal text and byte span, as written in the test's surface.
type ExpectedSpan = (&'static str, usize, usize);
type Case = (&'static str, &'static [ExpectedSpan], Option<ExpectedSpan>);

/// Public grammar identity of a declared kind, resolved by its grammar-surface
/// name (as registered by the source grammar), never from generated facts.
fn kind_id(document: &AdzeDocument, name: &str) -> SymbolId {
    document
        .language()
        .symbols()
        .iter()
        .find(|kind| kind.name() == name)
        .unwrap_or_else(|| panic!("kind {name} is registered"))
        .symbol_id()
}

fn node_text(document: &AdzeDocument, id: NodeId) -> Expected {
    let node = document.tree().node(id).expect("document-local target");
    let range = node.byte_range();
    (
        node.utf8_text().expect("utf8 node text").to_string(),
        range.start,
        range.end,
    )
}

/// Every physical node carrying the declared item identity, in tree order.
fn physical(document: &AdzeDocument, grammar_id: SymbolId) -> Vec<NodeId> {
    (0..document.tree().node_count())
        .map(NodeId::new)
        .filter(|id| {
            document
                .tree()
                .node(*id)
                .is_some_and(|node| node.grammar_id() == grammar_id)
        })
        .collect()
}

fn generated_items_carrier() -> (
    GeneratedOwnerProjection,
    GeneratedFieldOccurrence,
    GeneratedRepeatCarrier,
) {
    let program = split::LANGUAGE_DESCRIPTOR_V2
        .field_projection
        .expect("the optimized fixture transports a projection program");
    assert_eq!(program.projection_revision, 4);
    let (owner, items) = program
        .owners
        .iter()
        .find_map(|owner| {
            owner
                .alternatives
                .iter()
                .flat_map(|alternative| alternative.fields.iter())
                .find(|field| field.name == "items" && field.repeat.is_some())
                .map(|field| (*owner, *field))
        })
        .expect("one owner carries the fielded repeat occurrence");
    let repeat = items
        .repeat
        .expect("the repeat occurrence keeps its carrier");
    (owner, items, repeat)
}

#[test]
fn test_generated_optimized_repeat_owner_admits_its_own_projection_program() {
    // The producer records the split: the owner slot names the entry helper,
    // the carrier ordinals name the loop helper. Neither can be the target.
    let (owner, items, repeat) = generated_items_carrier();
    assert_ne!(
        repeat.entry, repeat.helper,
        "the optimized fixture must exercise the split carrier"
    );
    assert_eq!(
        owner.alternatives[0].rhs.get(items.position),
        Some(&repeat.entry),
        "the owner slot names the producer-declared entry"
    );
    assert_ne!(repeat.entry, items.target);
    assert_ne!(repeat.helper, items.target);
    // Validation is what the parse entry point performs before parsing.
    assert_eq!(split::LANGUAGE_DESCRIPTOR_V2.validate(), Ok(()));

    let cases: &[Case] = &[
        ("[]", &[], None),
        ("[!?]", &[], Some(("!?", 1, 3))),
        ("[a]", &[("a", 1, 2)], None),
        ("[a!?]", &[("a", 1, 2)], Some(("!?", 2, 4))),
        (
            "[abc!?]",
            &[("a", 1, 2), ("b", 2, 3), ("c", 3, 4)],
            Some(("!?", 4, 6)),
        ),
    ];
    for (source, expected_items, expected_note) in cases {
        let document = split::parse_document(source)
            .expect("a generated optimized-grammar parser admits its own program");
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert!(document.diagnostics().is_empty(), "{source:?}");
        assert_eq!(
            document.tree().root().byte_range(),
            0..source.len(),
            "{source:?}"
        );
        let item_target = kind_id(&document, "letter");
        let note_target = kind_id(&document, "note");
        let root = document.tree().root().node_id();
        assert_eq!(
            document.validate_fields_strict_at(root),
            Ok(()),
            "{source:?}"
        );
        let view = document
            .field_projection_view(root, &["items", "note"])
            .expect("the split repeat owner keeps a checked projection");
        let projected: Vec<NodeId> = view.nodes("items").map(|target| target.node_id()).collect();
        assert_eq!(
            projected,
            physical(&document, item_target),
            "{source:?}: only the declared item identity, in document order"
        );
        let actual: Vec<Expected> = projected
            .iter()
            .map(|id| node_text(&document, *id))
            .collect();
        let expected: Vec<Expected> = expected_items
            .iter()
            .map(|(text, start, end)| (text.to_string(), *start, *end))
            .collect();
        assert_eq!(actual, expected, "{source:?}");
        // An empty repetition contributes no occurrence; it never fabricates a
        // zero-width Empty/None target.
        if expected_items.is_empty() {
            assert!(projected.is_empty(), "{source:?}");
        }
        let notes: Vec<NodeId> = view.nodes("note").map(|target| target.node_id()).collect();
        assert_eq!(
            notes,
            physical(&document, note_target),
            "{source:?}: the sibling optional is unaffected"
        );
        match expected_note {
            None => assert!(notes.is_empty(), "absent optional at {source:?}"),
            Some((text, start, end)) => {
                assert_eq!(notes.len(), 1, "{source:?}");
                assert_eq!(
                    node_text(&document, notes[0]),
                    (text.to_string(), *start, *end),
                    "{source:?}"
                );
            }
        }

        // The typed CST consumes the same checked projection authority.
        let typed = split::syntax::source_file(&document)
            .expect("checked typed root for the generated split owner");
        let typed_items: Vec<(NodeId, Expected)> = typed
            .items()
            .into_iter()
            .map(|item| (item.node_id(), node_text(&document, item.node_id())))
            .collect();
        let expected_typed: Vec<(NodeId, Expected)> = projected
            .iter()
            .map(|id| (*id, node_text(&document, *id)))
            .collect();
        assert_eq!(typed_items, expected_typed, "{source:?}");
        let typed_note = typed
            .note()
            .map(|note| (note.node_id(), node_text(&document, note.node_id())));
        let expected_typed_note = notes.first().map(|id| (*id, node_text(&document, *id)));
        assert_eq!(typed_note, expected_typed_note, "{source:?}");
    }
}

/// Rebuild the generated program with one substituted owner field (and slot).
fn descriptor_with(
    owner: GeneratedOwnerProjection,
    rhs: &'static [u16],
    replacement: GeneratedFieldOccurrence,
) -> &'static GeneratedLanguageDescriptorV2 {
    let base = split::LANGUAGE_DESCRIPTOR_V2;
    let program = base.field_projection.expect("generated projection");
    // The fixture is single-alternative, so the substituted slot applies to
    // the one alternative's RHS.
    let alternatives: Vec<GeneratedOwnerAlternative> = owner
        .alternatives
        .iter()
        .map(|alternative| {
            let fields: Vec<GeneratedFieldOccurrence> = alternative
                .fields
                .iter()
                .map(|field| {
                    if field.name == replacement.name {
                        replacement
                    } else {
                        *field
                    }
                })
                .collect();
            GeneratedOwnerAlternative {
                rhs,
                fields: Box::leak(fields.into_boxed_slice()),
            }
        })
        .collect();
    let alternatives: &'static [GeneratedOwnerAlternative] =
        Box::leak(alternatives.into_boxed_slice());
    let owners: &'static [GeneratedOwnerProjection] = Box::leak(
        vec![GeneratedOwnerProjection {
            owner: owner.owner,
            alternatives,
        }]
        .into_boxed_slice(),
    );
    Box::leak(Box::new(GeneratedLanguageDescriptorV2 {
        field_projection: Some(GeneratedFieldProjectionV1 { owners, ..program }),
        ..base
    }))
}

#[test]
fn legacy_repeat_slot_cannot_be_granted_to_two_field_names() {
    use adze::generated_schema::{GeneratedFieldFact, GeneratedFieldSchemaV1};
    let base = split::LANGUAGE_DESCRIPTOR_V2;
    let (owner, items, _) = generated_items_carrier();
    let [alternative] = owner.alternatives else {
        panic!("expected the single split owner alternative");
    };
    let mut descriptor = *descriptor_with(owner, alternative.rhs, items);
    let mut program = descriptor.field_projection.unwrap();
    program.projection_revision = 3;
    descriptor.field_projection = Some(program);
    assert_eq!(descriptor.validate(), Ok(()));

    // Keep both fact sets self-consistent and the original optional note.
    // Only the second claim on the exact same repeat slot is invalid.
    let mut fields = alternative.fields.to_vec();
    fields.push(GeneratedFieldOccurrence {
        name: "note",
        ..items
    });
    let alternatives = Box::leak(Box::new([GeneratedOwnerAlternative {
        fields: Box::leak(fields.into_boxed_slice()),
        ..*alternative
    }]));
    program.owners = Box::leak(Box::new([GeneratedOwnerProjection {
        alternatives,
        ..owner
    }]));
    descriptor.field_projection = Some(program);
    let mut facts = base.field_schema.facts.to_vec();
    let note = facts
        .iter_mut()
        .find(|fact| fact.owner == owner.owner && fact.name == "note")
        .unwrap();
    let mut targets = note.targets.to_vec();
    targets.push(items.target);
    targets.sort_unstable();
    *note = GeneratedFieldFact {
        multiple: true,
        targets: Box::leak(targets.into_boxed_slice()),
        ..*note
    };
    descriptor.field_schema = GeneratedFieldSchemaV1 {
        facts: Box::leak(facts.into_boxed_slice()),
        ..base.field_schema
    };
    assert_eq!(
        descriptor.validate(),
        Err(GeneratedSchemaError::InvalidProjection)
    );
}

#[test]
fn test_generated_repeat_carrier_still_admits_untransformed_equality() {
    // Before left-recursion elimination entry and loop are the same helper.
    // That producer shape must keep validating: the relaxation is specifically
    // "entry may differ from the loop", not "the slot is unchecked".
    let (owner, items, repeat) = generated_items_carrier();
    let mut rhs: Vec<u16> = owner.alternatives[0].rhs.to_vec();
    rhs[items.position] = repeat.helper;
    let rhs: &'static [u16] = Box::leak(rhs.into_boxed_slice());
    let untransformed = GeneratedFieldOccurrence {
        repeat: Some(GeneratedRepeatCarrier {
            entry: repeat.helper,
            ..repeat
        }),
        ..items
    };
    assert_eq!(
        descriptor_with(owner, rhs, untransformed).validate(),
        Ok(()),
        "the untransformed carrier (entry == helper) stays admitted"
    );
}

#[test]
fn test_generated_repeat_carrier_rejects_mismatched_position_and_stale_entry() {
    let (owner, items, repeat) = generated_items_carrier();

    // A stale pre-#1472 pairing: the carrier still claims the loop helper as
    // the entry while the owner slot names the split entry. The slot and the
    // declared entry must agree, so this must be refused rather than silently
    // accepting either identity.
    let stale_entry = GeneratedFieldOccurrence {
        repeat: Some(GeneratedRepeatCarrier {
            entry: repeat.helper,
            ..repeat
        }),
        ..items
    };
    assert_eq!(
        descriptor_with(owner, owner.alternatives[0].rhs, stale_entry).validate(),
        Err(GeneratedSchemaError::InvalidProjection),
        "an entry that disagrees with the owner slot must be refused"
    );

    // A carrier position that names another slot is stale provenance even when
    // the entry itself is the real one.
    let mismatched_position = GeneratedFieldOccurrence {
        position: 0,
        ..items
    };
    assert_eq!(
        descriptor_with(owner, owner.alternatives[0].rhs, mismatched_position).validate(),
        Err(GeneratedSchemaError::InvalidProjection),
        "a position that does not name the declared entry must be refused"
    );

    // An entry whose transported rule shape cannot reach a two-alternative
    // loop is stale provenance: `note` is a single width-2 rule, neither a
    // single-symbol wrapper nor a copy of the loop alternatives.
    let document = split::parse_document("[]").expect("empty repetition parses");
    let note = kind_id(&document, "note");
    let mut rhs: Vec<u16> = owner.alternatives[0].rhs.to_vec();
    rhs[items.position] = note.0;
    let rhs: &'static [u16] = Box::leak(rhs.into_boxed_slice());
    let dead_end = GeneratedFieldOccurrence {
        repeat: Some(GeneratedRepeatCarrier {
            entry: note.0,
            ..repeat
        }),
        ..items
    };
    assert_eq!(
        descriptor_with(owner, rhs, dead_end).validate(),
        Err(GeneratedSchemaError::InvalidProjection),
        "an entry that does not reach the loop must be refused"
    );
}
