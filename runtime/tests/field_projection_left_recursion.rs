//! Executed end-to-end witness for left-recursion-transformed repeat origins.
//!
//! `GrammarOptimizer` rewrites a normalized repeat carrier
//! `H -> H item | base` into an entry plus a self-recursive loop helper. The
//! producer retains the allocated origin and retargets it, so the selected-node
//! projection must keep working instead of silently degrading the owner to
//! facts-only `Unavailable`.
//!
//! These controls drive a real parser (`Parser::new` over an LR(1) table built
//! from the optimized grammar) and read the resulting document projection. The
//! independent oracle is the declared item identity and its literal byte span,
//! never the projection's own output.

use adze::document::{AdzeDocument, NodeId, ParseOutcome};
use adze::parser_v4::Parser;
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{FieldId, Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};

fn token(id: u16, name: &str, pattern: TokenPattern) -> (SymbolId, Token) {
    (
        SymbolId(id),
        Token {
            name: name.to_string(),
            pattern,
            fragile: false,
        },
    )
}

/// `source_file -> "[", items: item*, note: note?, "]"`
///
/// The optional sits before the mandatory close: a nullable tail at end of the
/// rule is a separate pre-existing parser composition limit, not this seam.
fn mixed_grammar(repetition: Symbol) -> Grammar {
    let mut grammar = Grammar::new("left_recursion_field_projection".to_string());
    grammar.start_symbol = Some(SymbolId(10));
    grammar
        .rule_names
        .insert(SymbolId(10), "source_file".to_string());
    grammar.rule_names.insert(SymbolId(12), "note".to_string());
    grammar.fields.insert(FieldId(1), "items".to_string());
    grammar.fields.insert(FieldId(2), "note".to_string());
    for (id, token) in [
        token(1, "letter", TokenPattern::Regex("[a-z]".to_string())),
        token(2, "open", TokenPattern::String("[".to_string())),
        token(3, "close", TokenPattern::String("]".to_string())),
        token(4, "bang", TokenPattern::String("!".to_string())),
        token(5, "mark", TokenPattern::String("?".to_string())),
    ] {
        grammar.tokens.insert(id, token);
    }
    grammar.add_rule(Rule {
        lhs: SymbolId(10),
        rhs: vec![
            Symbol::Terminal(SymbolId(2)),
            repetition,
            Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(12)))),
            Symbol::Terminal(SymbolId(3)),
        ],
        fields: vec![(FieldId(1), 1), (FieldId(2), 2)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(0),
    });
    // Two distinct tokens so the optimizer cannot substitute a unit rule and
    // erase the named node identity the oracle observes.
    grammar.add_rule(Rule {
        lhs: SymbolId(12),
        rhs: vec![Symbol::Terminal(SymbolId(4)), Symbol::Terminal(SymbolId(5))],
        fields: vec![],
        precedence: None,
        associativity: None,
        production_id: ProductionId(2),
    });
    grammar.normalize();
    adze_ir::GrammarOptimizer::new().optimize(&mut grammar);
    grammar
}

fn repeating_grammar() -> Grammar {
    mixed_grammar(Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(1)))))
}

fn parser(grammar: Grammar) -> Parser {
    let first_follow = FirstFollowSets::compute(&grammar).expect("fixture FIRST/FOLLOW");
    let parse_table = build_lr1_automaton(&grammar, &first_follow).expect("fixture LR(1) table");
    Parser::new(
        grammar,
        parse_table,
        "left_recursion_field_projection".to_string(),
    )
}

fn assert_complete(document: &AdzeDocument, source: &str) {
    assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
    assert!(document.diagnostics().is_empty(), "{source:?}");
    assert_eq!(
        document.tree().root().byte_range(),
        0..source.len(),
        "{source:?}"
    );
}

fn node_text(document: &AdzeDocument, id: NodeId) -> (String, usize, usize) {
    let node = document.tree().node(id).expect("document-local target");
    let range = node.byte_range();
    (
        node.utf8_text().expect("utf8 node text").to_string(),
        range.start,
        range.end,
    )
}

fn leaf_id(symbol: &Symbol) -> SymbolId {
    match symbol {
        Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => *id,
        other => panic!("the repeat item must be a leaf, got {other:?}"),
    }
}

#[test]
fn test_split_repeat_projection_zero_one_several_and_absent_optional() {
    let grammar = repeating_grammar();
    assert_eq!(
        grammar.repeat_field_origins.len(),
        1,
        "the producer origin must survive optimization"
    );
    let origin = grammar.repeat_field_origins[0].clone();
    assert_ne!(
        origin.entry_helper(),
        origin.helper(),
        "the optimizer must split the carrier"
    );
    let item_target = leaf_id(origin.item());
    let mut parser = parser(grammar);
    type ExpectedTarget = (&'static str, usize, usize);
    let cases: &[(&str, &[ExpectedTarget], Option<ExpectedTarget>)] = &[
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
        let document = parser
            .parse_document(source)
            .expect("optimized grammar parses its own language");
        assert_complete(&document, source);
        let root = document.tree().root().node_id();
        assert_eq!(
            document.validate_fields_strict_at(root),
            Ok(()),
            "{source:?}"
        );
        let view = document
            .field_projection_view(root, &["items", "note"])
            .expect("the split repeat owner keeps a checked projection");
        // Independent oracle: the item targets are exactly the physical nodes
        // carrying the declared item identity, in document order.
        let expected_ids: Vec<NodeId> = (0..document.tree().node_count())
            .map(NodeId::new)
            .filter(|id| {
                document
                    .tree()
                    .node(*id)
                    .is_some_and(|node| node.grammar_id() == item_target)
            })
            .collect();
        let projected: Vec<NodeId> = view.nodes("items").map(|target| target.node_id()).collect();
        assert_eq!(projected, expected_ids, "{source:?}");
        let actual: Vec<(String, usize, usize)> = projected
            .iter()
            .map(|id| node_text(&document, *id))
            .collect();
        let expected: Vec<(String, usize, usize)> = expected_items
            .iter()
            .map(|(text, start, end)| (text.to_string(), *start, *end))
            .collect();
        assert_eq!(actual, expected, "{source:?}");
        // An empty repetition contributes no occurrence; it never fabricates a
        // zero-width Empty/None target.
        if expected_items.is_empty() {
            assert!(projected.is_empty(), "{source:?}");
        }
        let note: Vec<NodeId> = view.nodes("note").map(|target| target.node_id()).collect();
        match expected_note {
            None => assert!(note.is_empty(), "absent optional at {source:?}"),
            Some((text, start, end)) => {
                assert_eq!(note.len(), 1, "{source:?}");
                assert_eq!(
                    node_text(&document, note[0]),
                    (text.to_string(), *start, *end),
                    "{source:?}"
                );
            }
        }
    }
}

#[cfg(feature = "query")]
#[test]
fn checked_queries_over_optimized_ir_bind_each_prepared_slot_once() {
    use adze::query::compile_query_for_document;

    for repetition in [
        Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(1)))),
        Symbol::RepeatOne(Box::new(Symbol::Terminal(SymbolId(1)))),
    ] {
        let mut parser = parser(mixed_grammar(repetition));
        for source in ["[z]", "[abc!?]"] {
            let document = parser.parse_document(source).unwrap();
            assert_complete(&document, source);
            let query = compile_query_for_document(
                r#"(source_file . "[" . items: (letter @x)+ . note: (note @n)? . "]" .)"#,
                &document,
            )
            .unwrap();
            let matches = query.matches_document(&document).unwrap();
            let [selected] = matches.as_slice() else {
                panic!("one selected root for {source}, got {matches:?}");
            };
            let actual: Vec<_> = selected
                .captures
                .iter()
                .map(|capture| node_text(&document, capture.node_id))
                .collect();
            let expected = if source == "[z]" {
                vec![("z".to_owned(), 1, 2)]
            } else {
                vec![
                    ("a".to_owned(), 1, 2),
                    ("b".to_owned(), 2, 3),
                    ("c".to_owned(), 3, 4),
                    ("!?".to_owned(), 4, 6),
                ]
            };
            assert_eq!(actual, expected);
        }
    }
}

#[cfg(feature = "query")]
#[test]
fn grant_changes_are_detected_even_without_a_physical_field_table() {
    use adze::query::{QuerySchemaError, compile_query_for_document};

    let original = parser(repeating_grammar())
        .parse_document("[abc!?]")
        .unwrap();
    let mut changed = repeating_grammar();
    changed.fields.insert(FieldId(1), "others".into());
    let other = parser(changed).parse_document("[abc!?]").unwrap();
    for doc in [&original, &other] {
        assert_complete(doc, "[abc!?]");
        assert!(doc.language().fields().is_empty());
    }
    let pattern = "(source_file items: (letter @x)+)";
    let query = compile_query_for_document(pattern, &original).unwrap();
    assert_eq!(query.matches_document(&original).unwrap().len(), 1);
    assert!(compile_query_for_document(pattern, &other).is_err());
    assert!(matches!(
        query.matches_document(&other),
        Err(QuerySchemaError::SchemaMismatch { .. })
    ));
    let query = compile_query_for_document("(source_file others: (letter @x)+)", &other).unwrap();
    assert_eq!(query.matches_document(&other).unwrap()[0].captures.len(), 3);
}

#[test]
fn test_split_repeat_one_projection_requires_at_least_one_occurrence() {
    let grammar = mixed_grammar(Symbol::RepeatOne(Box::new(Symbol::Terminal(SymbolId(1)))));
    assert_eq!(
        grammar.repeat_field_origins.len(),
        1,
        "the producer origin must survive optimization"
    );
    let origin = grammar.repeat_field_origins[0].clone();
    assert_eq!(origin.kind(), adze_ir::RepeatKind::OneOrMore);
    assert_ne!(origin.entry_helper(), origin.helper());
    let item_target = leaf_id(origin.item());
    let mut parser = parser(grammar);
    for (source, expected) in [
        ("[a]", vec![("a", 1, 2)]),
        ("[abc!?]", vec![("a", 1, 2), ("b", 2, 3), ("c", 3, 4)]),
    ] {
        let document = parser.parse_document(source).expect("valid input");
        assert_complete(&document, source);
        let root = document.tree().root().node_id();
        assert_eq!(document.validate_fields_strict_at(root), Ok(()));
        let view = document
            .field_projection_view(root, &["items", "note"])
            .expect("split RepeatOne owner keeps a checked projection");
        let projected: Vec<NodeId> = view.nodes("items").map(|target| target.node_id()).collect();
        let expected_ids: Vec<NodeId> = (0..document.tree().node_count())
            .map(NodeId::new)
            .filter(|id| {
                document
                    .tree()
                    .node(*id)
                    .is_some_and(|node| node.grammar_id() == item_target)
            })
            .collect();
        assert_eq!(projected, expected_ids, "{source:?}");
        assert!(!projected.is_empty(), "one occurrence is the minimum");
        let actual: Vec<(String, usize, usize)> = projected
            .iter()
            .map(|id| node_text(&document, *id))
            .collect();
        let expected: Vec<(String, usize, usize)> = expected
            .into_iter()
            .map(|(text, start, end)| (text.to_string(), start, end))
            .collect();
        assert_eq!(actual, expected, "{source:?}");
    }
    // Zero occurrences stay impossible: the empty repetition cannot parse
    // Complete, and a failed document reports explicit incompleteness instead
    // of a silent empty field.
    let failed = parser
        .parse_document("[]")
        .expect("a failed parse still yields a document");
    assert_ne!(failed.outcome(), ParseOutcome::Complete);
    let root = failed.tree().root().node_id();
    assert!(failed.validate_fields_strict_at(root).is_err());
    assert!(failed.field_projection_view(root, &["items"]).is_err());
}
