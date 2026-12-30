//! Executed end-to-end witness for multi-alternative owner projection.
//!
//! A same-named field whose target kind differs per alternative used to make
//! `for_grammar` refuse the whole owner, because it admitted exactly one
//! prepared rule per owner. The document then recorded facts-only `Unavailable`
//! and every transitive typed-CST cast failed (#1483). The projection now
//! carries one program per prepared alternative.
//!
//! These controls drive a real parser (`Parser::new` over an LR(1) table built
//! from the fixture grammar) and read the resulting document projection. The
//! independent oracle is the declared alternative surface and the literal token
//! span, never the projection's own output.

use adze::document::{AdzeDocument, NodeId, ParseOutcome};
use adze::parser_v4::Parser;
use adze_glr_core::{FirstFollowSets, ParseTable, build_lr1_automaton};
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

fn rule(lhs: u16, rhs: Vec<Symbol>, fields: Vec<(FieldId, usize)>, id: u16) -> Rule {
    Rule {
        lhs: SymbolId(lhs),
        rhs,
        fields,
        precedence: None,
        associativity: None,
        production_id: ProductionId(id),
    }
}

fn base_grammar(name: &str) -> Grammar {
    let mut grammar = Grammar::new(name.to_string());
    grammar.start_symbol = Some(SymbolId(10));
    grammar
        .rule_names
        .insert(SymbolId(10), "source_file".to_string());
    grammar
        .rule_names
        .insert(SymbolId(11), "Payload".to_string());
    grammar.fields.insert(FieldId(1), "value".to_string());
    for (id, token) in [
        token(1, "num", TokenPattern::Regex(r"\d+".to_string())),
        token(2, "word", TokenPattern::Regex("[a-z]+".to_string())),
    ] {
        grammar.tokens.insert(id, token);
    }
    grammar.add_rule(rule(10, vec![Symbol::NonTerminal(SymbolId(11))], vec![], 0));
    grammar
}

/// `Payload -> num[value] | word[value]`: the same field over two target kinds.
fn direct_grammar() -> Grammar {
    let mut grammar = base_grammar("multi_alternative_direct");
    grammar.add_rule(rule(
        11,
        vec![Symbol::Terminal(SymbolId(1))],
        vec![(FieldId(1), 0)],
        1,
    ));
    grammar.add_rule(rule(
        11,
        vec![Symbol::Terminal(SymbolId(2))],
        vec![(FieldId(1), 0)],
        2,
    ));
    grammar.normalize();
    grammar
}

/// `Payload -> _Payload_Number | _Payload_Word`, with `value` declared on each
/// hidden variant's own all-leaf rule (the enum-variant shape from #1467).
fn hidden_variant_grammar() -> Grammar {
    let mut grammar = base_grammar("multi_alternative_hidden");
    grammar
        .rule_names
        .insert(SymbolId(12), "_Payload_Number".to_string());
    grammar
        .rule_names
        .insert(SymbolId(13), "_Payload_Word".to_string());
    for (id, helper, target) in [(1u16, 12u16, 1u16), (2, 13, 2)] {
        grammar.add_rule(rule(
            11,
            vec![Symbol::NonTerminal(SymbolId(helper))],
            vec![],
            id,
        ));
        grammar.add_rule(rule(
            helper,
            vec![Symbol::Terminal(SymbolId(target))],
            vec![(FieldId(1), 0)],
            id + 10,
        ));
    }
    grammar.normalize();
    grammar
}

fn parser(grammar: Grammar) -> Parser {
    let table = table_for(&grammar);
    Parser::new(grammar, table, "multi_alternative_projection".to_string())
}

/// Reproduce the emitted pipeline's field table.
///
/// `build_lr1_automaton` is the analysis table and leaves `field_names` and
/// `field_map` empty, while the generated parser fills both from the prepared
/// grammar (`tablegen`'s ABI builder). The projection's direct-observation path
/// reads observed edge fields, so this control table must carry the same
/// mapping the emitted table does.
fn with_generated_fields(grammar: &Grammar, mut table: ParseTable) -> ParseTable {
    let width = grammar
        .fields
        .keys()
        .map(|id| usize::from(id.0))
        .max()
        .unwrap_or(0)
        + 1;
    table.field_names = vec![String::new(); width];
    for (id, name) in &grammar.fields {
        table.field_names[usize::from(id.0)] = name.clone();
    }
    table.field_map = grammar
        .all_rules_with_ids()
        .flat_map(|(rule, prepared)| {
            prepared
                .fields
                .iter()
                .map(move |(field, position)| ((rule, *position as u16), field.0))
        })
        .collect();
    table
}

fn payload(document: &AdzeDocument) -> NodeId {
    (0..document.tree().node_count())
        .map(NodeId::new)
        .find(|id| document.tree().node(*id).unwrap().grammar_id() == SymbolId(11))
        .expect("the selected Payload node exists")
}

fn projected_text(document: &AdzeDocument, id: NodeId) -> Vec<String> {
    let view = document
        .field_projection_view(id, &["value"])
        .expect("an owner with complete facts keeps a checked projection");
    view.nodes("value")
        .map(|target| {
            document
                .tree()
                .node(target.node_id())
                .unwrap()
                .utf8_text()
                .unwrap()
                .to_string()
        })
        .collect()
}

fn assert_case(document: &AdzeDocument, source: &str, expected: &str) {
    assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
    assert!(document.diagnostics().is_empty(), "{source:?}");
    let id = payload(document);
    assert_eq!(
        document.validate_fields_strict_at(id),
        Ok(()),
        "{source:?} must not degrade to facts-only Unavailable"
    );
    assert_eq!(projected_text(document, id), vec![expected.to_string()]);
}

#[cfg(feature = "query")]
#[test]
fn analysis_table_keeps_direct_fields_without_inventing_physical_tags() {
    let grammar = direct_grammar();
    let ff = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    assert!(table.field_names.is_empty() && table.field_map.is_empty());
    let mut parser = Parser::new(grammar, table, "analysis_fields".into());
    for (source, pattern) in [
        ("7", "(Payload value: (num @n))"),
        ("word", "(Payload value: (word @n))"),
    ] {
        let document = parser.parse_document(source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        let owner = document.tree().node(payload(&document)).unwrap();
        assert!(owner.child_edges().all(|edge| edge.field_name().is_none()));
        assert_eq!(checked_text(&document, pattern), [[source]]);
        assert_case(&document, source, source);
    }
}

#[test]
#[cfg(feature = "query")]
fn analysis_table_keeps_prepared_hidden_alternatives() {
    let grammar = hidden_variant_grammar();
    let ff = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    assert!(table.field_names.is_empty() && table.field_map.is_empty());
    let mut parser = Parser::new(grammar, table, "analysis_fields".into());
    for (source, pattern) in [
        ("7", "(Payload value: (num @n))"),
        ("word", "(Payload value: (word @n))"),
    ] {
        let document = parser.parse_document(source).unwrap();
        assert_eq!(checked_text(&document, pattern), [[source]]);
        assert_case(&document, source, source);
    }
}

#[cfg(feature = "query")]
#[test]
fn analysis_positions_include_syntactic_children_presented_as_extras() {
    for hidden in [false, true] {
        let mut grammar = if hidden {
            hidden_variant_grammar()
        } else {
            direct_grammar()
        };
        let second = &mut grammar.rules.get_mut(&SymbolId(11)).unwrap()[1];
        second.rhs = vec![Symbol::Terminal(SymbolId(2)), Symbol::Terminal(SymbolId(1))];
        second.fields.clear();
        let (comment, declaration) = token(3, "comment", TokenPattern::String("#".into()));
        grammar.tokens.insert(comment, declaration);
        let ff = FirstFollowSets::compute(&grammar).unwrap();
        let original = build_lr1_automaton(&grammar, &ff).unwrap();
        let long = original
            .rules
            .iter()
            .position(|rule| rule.lhs == SymbolId(11) && rule.rhs_len == 2)
            .unwrap();
        for alias in [false, true] {
            let mut table = original.clone();
            let extra = if alias { comment } else { SymbolId(2) };
            table
                .symbol_metadata
                .iter_mut()
                .find(|entry| entry.symbol_id == extra)
                .unwrap()
                .is_extra = true;
            if alias {
                table.alias_sequences.resize(table.rules.len(), vec![]);
                table.alias_sequences[long] = vec![Some(comment), None];
            }
            let mut parser = Parser::new(grammar.clone(), table, "presented_extra".into());
            let pattern = "(Payload value: (num @v))";
            let short = parser.parse_document("7").unwrap();
            assert_case(&short, "7", "7");
            assert_eq!(checked_text(&short, pattern), [["7"]]);
            let long = parser.parse_document("x7").unwrap();
            assert_eq!(long.outcome(), ParseOutcome::Complete);
            let owner = payload(&long);
            let pre = long
                .tree()
                .node(owner)
                .unwrap()
                .child_edges()
                .next()
                .unwrap()
                .child()
                .unwrap();
            assert_eq!(pre.grammar_id(), SymbolId(2));
            assert!(
                pre.is_extra(),
                "fixture must exercise the presentation flag"
            );
            assert!(
                projected_text(&long, owner).is_empty(),
                "hidden={hidden}, alias={alias}"
            );
            assert!(checked_text(&long, pattern).is_empty());
        }
    }
}

#[cfg(feature = "query")]
#[test]
fn tagged_reductions_keep_the_selected_rhs_despite_display_flags() {
    for optional in [true, false] {
        let mut grammar = base_grammar("tagged_width");
        let num = Symbol::Terminal(SymbolId(1));
        let mut rhs = vec![Symbol::Terminal(SymbolId(2)), num.clone()];
        if optional {
            let (bang, token) = token(3, "bang", TokenPattern::String("!".into()));
            grammar.tokens.insert(bang, token);
            let suffix = Symbol::Terminal(bang);
            grammar.add_rule(rule(
                11,
                vec![Symbol::Optional(Box::new(num)), suffix.clone()],
                vec![(FieldId(1), 0)],
                1,
            ));
            rhs.push(suffix);
        }
        let fields = if optional {
            vec![]
        } else {
            vec![(FieldId(1), 1)]
        };
        grammar.add_rule(rule(11, rhs, fields, 2));
        grammar.try_normalize().unwrap();
        let mut table = table_for(&grammar);
        table
            .symbol_metadata
            .iter_mut()
            .find(|entry| entry.symbol_id == SymbolId(2))
            .unwrap()
            .is_extra = true;
        let mut parser = Parser::new(grammar, table, "tagged_width".into());
        let pattern = "(Payload value: (num @v))";
        if optional {
            let short = parser.parse_document("7!").unwrap();
            assert_case(&short, "7!", "7");
            assert_eq!(checked_text(&short, pattern), [["7"]]);
        }
        let source = if optional { "x7!" } else { "x7" };
        let long = parser.parse_document(source).unwrap();
        assert_eq!(long.outcome(), ParseOutcome::Complete);
        let owner = payload(&long);
        let pre = long
            .tree()
            .node(owner)
            .unwrap()
            .child_edges()
            .next()
            .unwrap()
            .child()
            .unwrap();
        assert_eq!(pre.grammar_id(), SymbolId(2));
        assert!(pre.is_extra());
        if optional {
            assert!(checked_text(&long, pattern).is_empty());
            assert!(projected_text(&long, owner).is_empty());
        } else {
            assert_eq!(checked_text(&long, pattern), [["7"]]);
            assert_case(&long, "x7", "7");
        }
    }
}

#[cfg(feature = "query")]
#[test]
fn analysis_positions_cannot_override_another_grammar_or_a_partial_field_table() {
    let grammar = direct_grammar();
    let ff = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let mut stale = table.clone();
    stale.grammar.rules.get_mut(&SymbolId(11)).unwrap()[0]
        .fields
        .clear();
    let mut names_only = table.clone();
    names_only.field_names = vec![String::new(), "value".to_string()];
    let mut map_only = with_generated_fields(&grammar, table);
    map_only.field_names.clear();
    for incomplete in [stale, names_only, map_only] {
        let mut parser = Parser::new(grammar.clone(), incomplete, "stale".into());
        let doc = parser.parse_document("7").unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert!(doc.validate_fields_strict_at(payload(&doc)).is_err());
        assert!(checked_text(&doc, "(Payload value: (num @n))").is_empty());
    }
}

#[test]
fn test_direct_multi_alternative_owner_projects_each_declared_target() {
    let grammar = direct_grammar();
    let plan = adze_tablegen::field_projection::for_grammar(&grammar);

    let mut parser = parser(grammar);
    for (source, expected) in [("7", "7"), ("42", "42"), ("x", "x"), ("word", "word")] {
        let document = parser.parse_document(source).expect("fixture parses");
        assert_case(&document, source, expected);
    }

    let owner = plan
        .iter()
        .find(|owner| owner.owner == SymbolId(11))
        .expect("a fully encoded multi-alternative owner is admitted");
    assert_eq!(
        owner.alternatives.len(),
        2,
        "one program per declared alternative"
    );
    assert_eq!(owner.alternatives[0].rhs, vec![SymbolId(1)]);
    assert_eq!(owner.alternatives[1].rhs, vec![SymbolId(2)]);
    assert_eq!(owner.alternatives[0].fields[0].target, SymbolId(1));
    assert_eq!(owner.alternatives[1].fields[0].target, SymbolId(2));
}

#[test]
fn test_direct_multi_alternative_facts_compose_across_alternatives() {
    let mut parser = parser(direct_grammar());
    let document = parser.parse_document("7").expect("fixture parses");
    let facts = document
        .language()
        .checked_field_semantics(SymbolId(11), "value")
        .expect("canonical schema is available")
        .expect("the field is transported")
        .clone();
    assert!(facts.required, "every alternative binds `value`");
    assert!(!facts.multiple, "`value` occurs once per alternative");
    assert_eq!(
        facts.target_kinds,
        vec![SymbolId(1), SymbolId(2)],
        "both alternative target kinds are transported"
    );
}

#[test]
fn test_hidden_variant_owner_projects_the_declared_field_through_the_helper() {
    // This is the enum-variant shape: the owner's alternative is one hidden
    // wrapper and the declared field sits on the wrapper's own rule. The
    // owner must be admitted through the explicit helper transition instead of
    // being refused as a multi-alternative owner.
    let grammar = hidden_variant_grammar();
    let plan = adze_tablegen::field_projection::for_grammar(&grammar);

    let mut parser = parser(grammar);
    for (source, expected) in [("7", "7"), ("x", "x")] {
        let document = parser.parse_document(source).expect("fixture parses");
        assert_case(&document, source, expected);
    }

    let owner = plan
        .iter()
        .find(|owner| owner.owner == SymbolId(11))
        .expect("the enum owner is admitted");
    assert_eq!(owner.alternatives.len(), 2);
    for (alternative, (helper, target)) in owner.alternatives.iter().zip([(12u16, 1u16), (13, 2)]) {
        assert_eq!(alternative.rhs, vec![SymbolId(helper)]);
        let field = &alternative.fields[0];
        assert_eq!(field.name, "value");
        assert_eq!(field.target, SymbolId(target));
        let transparent = field
            .transparent
            .as_ref()
            .expect("the hidden helper transition is explicit");
        assert_eq!(transparent.helper, SymbolId(helper));
        assert_eq!(transparent.position, 0);
    }
}

#[test]
fn test_single_alternative_owner_still_projects_positionally() {
    // Regression guard: the alternative dimension must not change the
    // single-alternative path every existing generated owner uses.
    let mut grammar = base_grammar("single_alternative");
    grammar.add_rule(rule(
        11,
        vec![Symbol::Terminal(SymbolId(1))],
        vec![(FieldId(1), 0)],
        1,
    ));
    grammar.normalize();
    let plan = adze_tablegen::field_projection::for_grammar(&grammar);
    let owner = plan
        .iter()
        .find(|owner| owner.owner == SymbolId(11))
        .expect("single-alternative owner is admitted");
    assert_eq!(owner.alternatives.len(), 1);
    let mut parser = parser(grammar);
    let document = parser.parse_document("7").expect("fixture parses");
    assert_case(&document, "7", "7");
}

#[test]
fn test_optional_field_omitted_by_the_selected_alternative_is_empty() {
    for (mut grammar, binding_owner, alternative) in
        [(direct_grammar(), 11, 1), (hidden_variant_grammar(), 13, 0)]
    {
        grammar.rules.get_mut(&SymbolId(binding_owner)).unwrap()[alternative]
            .fields
            .clear();
        let mut parser = parser(grammar);
        let present = parser.parse_document("7").unwrap();
        assert_case(&present, "7", "7");
        #[cfg(feature = "query")]
        assert_eq!(checked_text(&present, "(Payload value: (num @x))"), [["7"]]);
        let document = parser.parse_document("word").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        let fact = document
            .language()
            .checked_field_semantics(SymbolId(11), "value")
            .unwrap()
            .unwrap();
        assert!(!fact.required && !fact.multiple);
        assert_eq!(fact.target_kinds, vec![SymbolId(1)]);
        let id = payload(&document);
        assert_eq!(document.validate_fields_strict_at(id), Ok(()));
        assert!(projected_text(&document, id).is_empty());
        #[cfg(feature = "query")]
        assert!(checked_text(&document, "(Payload value: (num @x))").is_empty());
    }
}

fn table_for(grammar: &Grammar) -> ParseTable {
    let first_follow = FirstFollowSets::compute(grammar).unwrap();
    with_generated_fields(
        grammar,
        build_lr1_automaton(grammar, &first_follow).unwrap(),
    )
}

fn assert_incomplete(grammar: Grammar, table: ParseTable, source: &str) {
    let mut parser = Parser::new(grammar, table, "stale_fields".into());
    let doc = parser.parse_document(source).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    let id = payload(&doc);
    let expected = adze::document::FieldProjectionError::Incomplete { node: id };
    assert_eq!(doc.validate_fields_strict_at(id), Err(expected.clone()));
    assert_eq!(
        doc.field_projection_view(id, &["value"]).unwrap_err(),
        expected
    );
}

#[test]
fn test_extra_binding_allowed_only_in_another_alternative_is_rejected() {
    // num[value] word  |  word[value] num[value]. The merged owner fact
    // admits two targets, but the selected number-first rule admits one.
    let mut grammar = direct_grammar();
    let rules = grammar.rules.get_mut(&SymbolId(11)).unwrap();
    rules[0].rhs.push(Symbol::Terminal(SymbolId(2)));
    rules[1].rhs.push(Symbol::Terminal(SymbolId(1)));
    rules[1].fields.push((FieldId(1), 1));

    let mut valid = parser(grammar.clone());
    assert_case(&valid.parse_document("7x").unwrap(), "7x", "7");
    let doc = valid.parse_document("x7").unwrap();
    assert_eq!(projected_text(&doc, payload(&doc)), ["x", "7"]);

    let mut table = table_for(&grammar);
    let number_first = grammar
        .all_rules_with_ids()
        .find(|(_, r)| r.lhs == SymbolId(11) && r.rhs[0] == Symbol::Terminal(SymbolId(1)))
        .unwrap()
        .0;
    table.field_map.insert((number_first, 1), 1);
    assert_incomplete(grammar, table, "7x");
}

#[test]
fn test_hoisted_binding_requires_the_inner_field_edge() {
    let grammar = hidden_variant_grammar();
    let mut table = table_for(&grammar);
    assert!(!table.field_map.is_empty());
    table.field_map.clear();
    assert_incomplete(grammar, table, "7");
}

#[test]
fn test_hidden_rule_rejects_an_undeclared_inner_binding() {
    let mut grammar = hidden_variant_grammar();
    let rule = &mut grammar.rules.get_mut(&SymbolId(12)).unwrap()[0];
    rule.rhs.push(Symbol::Terminal(SymbolId(2)));
    let mut table = table_for(&grammar);
    let hidden = grammar
        .all_rules_with_ids()
        .find(|(_, r)| r.lhs == SymbolId(12))
        .unwrap()
        .0;
    table.field_map.insert((hidden, 1), 1);
    assert_incomplete(grammar, table, "7x");
}

#[test]
fn test_outer_field_over_unfielded_hidden_wrapper_keeps_the_outer_binding() {
    let mut grammar = hidden_variant_grammar();
    for id in [12, 13] {
        grammar.rules.get_mut(&SymbolId(id)).unwrap()[0]
            .fields
            .clear();
    }
    for rule in grammar.rules.get_mut(&SymbolId(11)).unwrap() {
        rule.fields.push((FieldId(1), 0));
    }
    let mut valid = parser(grammar.clone());
    assert_case(&valid.parse_document("7").unwrap(), "7", "7");
    let mut table = table_for(&grammar);
    table.field_map.clear();
    assert_incomplete(grammar, table, "7");
}

#[test]
fn test_hoisted_bindings_use_inner_slot_order() {
    let mut grammar = hidden_variant_grammar();
    let rule = &mut grammar.rules.get_mut(&SymbolId(12)).unwrap()[0];
    rule.rhs.push(Symbol::Terminal(SymbolId(2)));
    rule.fields.insert(0, (FieldId(1), 1));
    let doc = parser(grammar).parse_document("7x").unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert_eq!(projected_text(&doc, payload(&doc)), ["7", "x"]);
    #[cfg(feature = "query")]
    assert_eq!(
        checked_text(&doc, "(Payload value: (num @v) value: (word @v))"),
        [["7", "x"]]
    );
}

#[cfg(feature = "query")]
fn checked_text<'a>(doc: &'a AdzeDocument, pattern: &str) -> Vec<Vec<&'a str>> {
    adze::query::compile_query_for_document(pattern, doc)
        .unwrap()
        .matches_document(doc)
        .unwrap()
        .iter()
        .map(|m| {
            m.captures
                .iter()
                .map(|c| doc.tree().node(c.node_id).unwrap().utf8_text().unwrap())
                .collect()
        })
        .collect()
}

#[cfg(feature = "query")]
#[test]
fn checked_fields_share_a_helper_only_at_distinct_inner_positions() {
    let mut grammar = hidden_variant_grammar();
    grammar.fields.insert(FieldId(2), "other".into());
    let rule = &mut grammar.rules.get_mut(&SymbolId(12)).unwrap()[0];
    rule.rhs.push(Symbol::Terminal(SymbolId(2)));
    rule.fields.insert(0, (FieldId(2), 1));
    let doc = parser(grammar).parse_document("7x").unwrap();
    assert_case(&doc, "7x", "7");
    let tail = doc
        .field_projection_view(payload(&doc), &["other"])
        .unwrap();
    let ids: Vec<_> = tail.nodes("other").map(|n| n.node_id()).collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(doc.tree().node(ids[0]).unwrap().byte_range(), 1..2);
    assert_eq!(checked_text(&doc, "(Payload value: (num @x))"), [["7"]]);
    assert_eq!(checked_text(&doc, "(Payload other: (word @y))"), [["x"]]);
    assert_eq!(
        checked_text(&doc, "(Payload value: (num @x) other: (word @y))"),
        [["7", "x"]]
    );
    assert!(checked_text(&doc, "(Payload other: (word @y) value: (num @x))").is_empty());
    // As in Tree-sitter, naming one field keeps the helper's other parts.
    assert_eq!(
        checked_text(&doc, "(Payload value: (num @x) (word @y))"),
        [["7", "x"]]
    );
}

#[test]
fn test_multi_child_hidden_rule_does_not_shadow_a_direct_unary_alternative() {
    // Payload -> num[value] | _Word, _Word -> word num[value]. A single
    // selected number cannot be an elision of a two-child helper.
    let mut grammar = hidden_variant_grammar();
    grammar.rules.get_mut(&SymbolId(11)).unwrap()[0] = rule(
        11,
        vec![Symbol::Terminal(SymbolId(1))],
        vec![(FieldId(1), 0)],
        1,
    );
    grammar.rules.get_mut(&SymbolId(13)).unwrap()[0] = rule(
        13,
        vec![Symbol::Terminal(SymbolId(2)), Symbol::Terminal(SymbolId(1))],
        vec![(FieldId(1), 1)],
        12,
    );
    let mut parser = parser(grammar);
    assert_case(&parser.parse_document("7").unwrap(), "7", "7");
    assert_case(&parser.parse_document("x7").unwrap(), "x7", "7");
}

/// Payload -> num[value] num word?[tail] | word[value] (or word*[tail]).
/// A nearby carrier cannot certify a moved, missing or extra direct FIELD.
/// Both numbers have the same grammar identity, so shape alone cannot
/// distinguish the correct child.
fn mixed_grammar(carrier: Symbol) -> Grammar {
    let mut grammar = base_grammar("mixed_field_bindings");
    grammar.tokens.get_mut(&SymbolId(1)).unwrap().pattern = TokenPattern::Regex("[0-9]".into());
    grammar.fields.insert(FieldId(2), "tail".into());
    grammar.add_rule(rule(
        11,
        vec![
            Symbol::Terminal(SymbolId(1)),
            Symbol::Terminal(SymbolId(1)),
            carrier,
        ],
        vec![(FieldId(1), 0), (FieldId(2), 2)],
        1,
    ));
    grammar.add_rule(rule(
        11,
        vec![Symbol::Terminal(SymbolId(2))],
        vec![(FieldId(1), 0)],
        2,
    ));
    grammar.normalize();
    grammar
}

#[cfg(feature = "query")]
#[test]
fn recovered_mixed_fields_keep_only_the_observed_direct_occurrence() {
    use adze::query::{compile_query_for_document, matcher_v2::QueryMatcher};
    let mut grammar = base_grammar("mixed_recovery");
    for (id, name, target) in [(12, "Text", 2), (13, "Numeric", 1)] {
        grammar.rule_names.insert(SymbolId(id), name.into());
        grammar.supertypes.push(SymbolId(id));
        grammar.add_rule(rule(
            id,
            vec![Symbol::Terminal(SymbolId(target))],
            vec![],
            id,
        ));
    }
    grammar.add_rule(rule(
        11,
        vec![
            Symbol::Terminal(SymbolId(2)),
            Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1)))),
        ],
        vec![(FieldId(1), 0), (FieldId(1), 1)],
        1,
    ));
    grammar.normalize();
    let mut parser = parser(grammar);
    let clean = parser.parse_document("abc7").unwrap();
    assert_eq!(clean.outcome(), ParseOutcome::Complete);
    for (supertype, expected) in [("Text", "abc"), ("Numeric", "7")] {
        let kind = format!("(Payload value: ({supertype} @v))");
        assert_eq!(checked_text(&clean, &kind), [[expected]]);
    }
    assert_eq!(
        checked_text(&clean, "(Payload value: (word @v) value: (num @n))"),
        [["abc", "7"]]
    );
    let pattern = "(Payload value: (word @v))";
    for source in ["abc7@", "@abc7", "abc@"] {
        let doc = parser.parse_document(source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Recovered);
        let query = compile_query_for_document(pattern, &doc).unwrap();
        let matcher = QueryMatcher::new(&query, "", &[]);
        let raw = matcher.matches_document(&doc);
        assert_eq!(raw.len(), 1);
        assert_eq!(checked_text(&doc, pattern), [["abc"]], "{source}");
        assert_eq!(
            checked_text(&doc, "(Payload value: (Text @v))"),
            [["abc"]],
            "{source}"
        );
        let checked = query.matches_document(&doc).unwrap();
        assert_eq!(raw[0].captures[0].node_id, checked[0].captures[0].node_id);
        // One branch with a verified field is enough.
        for either in [
            "(Payload [value: (num) @n value: (word) @v])",
            "(Payload value: [(num) @n (word) @v])",
        ] {
            assert_eq!(checked_text(&doc, either), [["abc"]], "{source}: {either}");
        }
        for unavailable in [
            "(Payload value: (Numeric @n))",
            "(Payload value: (Numeric @n)*)",
            "(Payload value: (num @n))",
            "(Payload value: (num @n)*)",
            "(Payload value: (word @v) value: (num @n)*)",
            "(Payload value: (word @v) [value: (num) @n value: (num) @n])",
        ] {
            assert!(
                checked_text(&doc, unavailable).is_empty(),
                "{source}: {unavailable}"
            );
        }
    }
}

#[cfg(feature = "query")]
#[test]
fn recovered_unselected_carrier_never_uses_an_unrelated_tag() {
    use adze::query::{
        DocumentQueryError, QueryError, compile_query_for_document, matcher_v2::QueryMatcher,
    };
    for carrier in [
        Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(2)))),
        Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(2)))),
    ] {
        let repeating = matches!(&carrier, Symbol::Repeat(_));
        let grammar = mixed_grammar(carrier);
        let direct = grammar
            .all_rules_with_ids()
            .find(|(_, r)| r.lhs == SymbolId(11) && r.rhs == [Symbol::Terminal(SymbolId(2))])
            .unwrap()
            .0;
        let table = table_for(&grammar);
        let mut moved = table.clone();
        assert_eq!(moved.field_map.insert((direct, 0), 2), Some(1));
        let mut stale = Parser::new(grammar.clone(), moved, "stale_tag".into());
        let mut valid = Parser::new(grammar, table, "intact_tag".into());
        for source in ["abc@", "@abc"] {
            let doc = stale.parse_document(source).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Recovered);
            let pattern = "(Payload tail: (word @x))";
            let query = compile_query_for_document(pattern, &doc).unwrap();
            let matcher = QueryMatcher::new(&query, "", &[]);
            let raw = matcher.matches_document(&doc);
            assert_eq!(raw.len(), 1);
            assert_eq!(
                doc.tree()
                    .node(raw[0].captures[0].node_id)
                    .unwrap()
                    .utf8_text()
                    .unwrap(),
                "abc"
            );
            assert!(checked_text(&doc, pattern).is_empty(), "{source}");
            let intact = valid.parse_document(source).unwrap();
            assert_eq!(intact.outcome(), ParseOutcome::Recovered);
            assert_eq!(
                checked_text(&intact, "(Payload value: (word @x))"),
                [["abc"]]
            );
            for recovered in [&doc, &intact] {
                assert!(checked_text(recovered, "(Payload tail: (word @x)?)").is_empty());
                let star = "(Payload tail: (word @x)*)";
                if repeating {
                    assert!(checked_text(recovered, star).is_empty());
                } else {
                    assert!(matches!(
                        compile_query_for_document(star, recovered),
                        Err(DocumentQueryError::Query(QueryError::InvalidQuantifier {
                            quantifier: "*",
                            ..
                        }))
                    ));
                }
            }
        }
        let clean = valid.parse_document("12abc").unwrap();
        assert_eq!(clean.outcome(), ParseOutcome::Complete);
        assert_eq!(checked_text(&clean, "(Payload tail: (word @x))"), [["abc"]]);
    }
}

#[cfg(feature = "query")]
#[test]
fn checked_field_does_not_trust_a_stale_tag_for_an_absent_carrier() {
    use adze::query::{compile_query_for_document, matcher_v2::QueryMatcher};
    for carrier in [
        Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1)))),
        Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(1)))),
    ] {
        let grammar = mixed_grammar(carrier);
        let rule_id = grammar
            .all_rules_with_ids()
            .find(|(_, r)| r.lhs == SymbolId(11) && r.rhs.len() == 3)
            .unwrap()
            .0;
        let mut moved = table_for(&grammar);
        assert_eq!(moved.field_map.remove(&(rule_id, 2)), Some(2));
        moved.field_map.insert((rule_id, 1), 2);
        let mut stale = Parser::new(grammar, moved, "moved_carrier".into());
        let doc = stale.parse_document("78").unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert!(doc.validate_fields_strict_at(payload(&doc)).is_err());
        let pattern = "(Payload tail: (num @x))";
        let query = compile_query_for_document(pattern, &doc).unwrap();
        let matcher = QueryMatcher::new(&query, "", &[]);
        let raw = matcher.matches_document(&doc);
        assert_eq!(raw.len(), 1);
        let node = doc.tree().node(raw[0].captures[0].node_id).unwrap();
        assert_eq!(node.utf8_text().unwrap(), "8");
        assert!(matcher.matches_document_checked(&doc).unwrap().is_empty());
        assert!(checked_text(&doc, pattern).is_empty());
        assert!(checked_text(&doc, "(Payload tail: (num @x)?)").is_empty());
    }
}

fn assert_mixed_bindings(carrier: Symbol) {
    let grammar = mixed_grammar(carrier);
    let mut valid = parser(grammar.clone());
    for (source, value, tail) in [("78x", "7", Some("x")), ("78", "7", None), ("x", "x", None)] {
        let doc = valid.parse_document(source).unwrap();
        assert_case(&doc, source, value);
        let view = doc
            .field_projection_view(payload(&doc), &["value", "tail"])
            .unwrap();
        let actual: Vec<_> = view
            .nodes("tail")
            .map(|target| {
                doc.tree()
                    .node(target.node_id())
                    .unwrap()
                    .utf8_text()
                    .unwrap()
            })
            .collect();
        assert_eq!(actual, tail.into_iter().collect::<Vec<_>>());
    }
    let rule_id = grammar
        .all_rules_with_ids()
        .find(|(_, r)| r.lhs == SymbolId(11) && r.rhs.len() == 3)
        .unwrap()
        .0;
    let mut moved = table_for(&grammar);
    assert_eq!(moved.field_map.remove(&(rule_id, 0)), Some(1));
    moved.field_map.insert((rule_id, 1), 1);
    let mut stale = Parser::new(grammar.clone(), moved.clone(), "moved_binding".into());
    let doc = stale.parse_document("78x").unwrap();
    let physical: Vec<_> = (0..doc.tree().node_count())
        .map(NodeId::new)
        .filter_map(|id| doc.tree().node(id))
        .filter(|node| node.field_name() == Some("value"))
        .map(|node| node.utf8_text().unwrap())
        .collect();
    assert_eq!(physical, ["8"]);
    assert_incomplete(grammar.clone(), moved, "78x");

    let mut extra = table_for(&grammar);
    extra.field_map.insert((rule_id, 1), 1);
    assert_incomplete(grammar.clone(), extra, "78");
    let mut missing = table_for(&grammar);
    missing.field_map.remove(&(rule_id, 0));
    assert_incomplete(grammar, missing, "78");
}

#[test]
fn test_optional_sibling_does_not_mask_a_stale_direct_binding() {
    assert_mixed_bindings(Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(2)))));
}

#[test]
fn test_repeat_sibling_does_not_mask_a_stale_direct_binding() {
    assert_mixed_bindings(Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(2)))));
}

#[test]
fn test_nested_hidden_binding_cannot_vanish_in_an_optional_alternative() {
    // Payload -> _A | _B | '-', _A -> _Inner, _Inner -> num[value],
    // _B -> num[value] word. The aggregate facts allow no value for '-'
    // but can never justify omitting '7' from the first alternative.
    let mut grammar = hidden_variant_grammar();
    grammar.rule_names.insert(SymbolId(14), "_Inner".into());
    let (id, dash) = token(3, "dash", TokenPattern::String("-".into()));
    grammar.tokens.insert(id, dash);
    grammar.add_rule(rule(11, vec![Symbol::Terminal(id)], vec![], 3));
    grammar.rules.get_mut(&SymbolId(12)).unwrap()[0] =
        rule(12, vec![Symbol::NonTerminal(SymbolId(14))], vec![], 11);
    grammar.rules.get_mut(&SymbolId(13)).unwrap()[0] = rule(
        13,
        vec![Symbol::Terminal(SymbolId(1)), Symbol::Terminal(SymbolId(2))],
        vec![(FieldId(1), 0)],
        12,
    );
    grammar.add_rule(rule(
        14,
        vec![Symbol::Terminal(SymbolId(1))],
        vec![(FieldId(1), 0)],
        13,
    ));
    let mut parser = parser(grammar.clone());
    for source in ["7", "7x", "-"] {
        let doc = parser.parse_document(source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        let id = payload(&doc);
        let expected = adze::document::FieldProjectionError::Unavailable { node: id };
        assert_eq!(doc.validate_fields_strict_at(id), Err(expected.clone()));
        assert_eq!(
            doc.field_projection_view(id, &["value"]).unwrap_err(),
            expected
        );
    }
    // Revision 4 only encodes one hop. Omit the entire owner program.
    assert!(
        !adze_tablegen::field_projection::for_grammar(&grammar)
            .iter()
            .any(|plan| plan.owner == SymbolId(11))
    );
}

#[test]
fn test_direct_binding_does_not_hide_a_same_named_hoist_from_another_slot() {
    // Payload -> num[value] _Outer | word[value], _Outer -> _Inner,
    // _Inner -> num[value]. Both positions contribute a distinct value.
    for (nested_position, alternatives) in [(0, 2), (1, 2), (0, 1), (1, 1)] {
        let mut grammar = direct_grammar();
        grammar.tokens.get_mut(&SymbolId(1)).unwrap().pattern = TokenPattern::Regex("[0-9]".into());
        grammar.rule_names.insert(SymbolId(12), "_Outer".into());
        grammar.rule_names.insert(SymbolId(13), "_Inner".into());
        let rules = grammar.rules.get_mut(&SymbolId(11)).unwrap();
        rules.truncate(alternatives);
        let direct = &mut rules[0];
        direct
            .rhs
            .insert(nested_position, Symbol::NonTerminal(SymbolId(12)));
        direct.fields[0].1 = 1 - nested_position;
        grammar.add_rule(rule(12, vec![Symbol::NonTerminal(SymbolId(13))], vec![], 3));
        grammar.add_rule(rule(
            13,
            vec![Symbol::Terminal(SymbolId(1))],
            vec![(FieldId(1), 0)],
            4,
        ));

        let mut reader = parser(grammar);
        let doc = reader.parse_document("78").unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        let mut physical: Vec<_> = (0..doc.tree().node_count())
            .map(|i| doc.tree().node(NodeId::new(i)).unwrap())
            .filter(|node| node.field_name() == Some("value"))
            .map(|node| node.utf8_text().unwrap())
            .collect();
        physical.sort_unstable();
        assert_eq!(physical, ["7", "8"]);
        let id = payload(&doc);
        assert_eq!(
            doc.field_projection_view(id, &["value"]).map(|_| ()),
            Err(adze::document::FieldProjectionError::Unavailable { node: id })
        );
        let fact = doc
            .language()
            .checked_field_semantics(SymbolId(11), "value")
            .unwrap()
            .unwrap();
        assert!(fact.required && fact.multiple);
    }
}

#[test]
fn test_repeat_one_keeps_its_required_first_item_after_optimization() {
    // Payload -> num+[value] | word[value]. The optimizer moves the
    // mandatory number to the entry and leaves a nullable loop.
    let mut grammar = base_grammar("split_repeat_one");
    grammar.tokens.get_mut(&SymbolId(1)).unwrap().pattern = TokenPattern::Regex("[0-9]".into());
    grammar.add_rule(rule(
        11,
        vec![Symbol::RepeatOne(Box::new(Symbol::Terminal(SymbolId(1))))],
        vec![(FieldId(1), 0)],
        1,
    ));
    grammar.add_rule(rule(
        11,
        vec![Symbol::Terminal(SymbolId(2))],
        vec![(FieldId(1), 0)],
        2,
    ));
    grammar.normalize();
    for optimized in [false, true] {
        if optimized {
            adze_ir::GrammarOptimizer::new().optimize(&mut grammar);
        }
        let origin = &grammar.repeat_field_origins[0];
        assert_eq!(origin.entry_helper() != origin.helper(), optimized);
        let owner = grammar.find_symbol_by_name("Payload").unwrap();
        let mut parser = parser(grammar.clone());
        for (source, expected) in [
            ("7", vec!["7"]),
            ("78", vec!["7", "8"]),
            ("abc", vec!["abc"]),
        ] {
            let doc = parser.parse_document(source).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Complete);
            let id = (0..doc.tree().node_count())
                .map(NodeId::new)
                .find(|id| doc.tree().node(*id).unwrap().grammar_id() == owner)
                .unwrap();
            let fact = doc
                .language()
                .checked_field_semantics(owner, "value")
                .unwrap()
                .unwrap();
            assert!(fact.required && fact.multiple);
            assert_eq!(projected_text(&doc, id), expected);
        }
        #[cfg(feature = "query")]
        for source in ["abc@", "@abc", "78@", "@78"] {
            use adze::query::{compile_query_for_document, matcher_v2::QueryMatcher};
            let doc = parser.parse_document(source).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Recovered, "{source}");
            let pattern = "(Payload value: (word @v))";
            let query = compile_query_for_document(pattern, &doc).unwrap();
            let raw = QueryMatcher::new(&query, "", &[]).matches_document(&doc);
            if source.contains("abc") {
                assert_eq!(raw.len(), 1, "{source}");
                assert_eq!(checked_text(&doc, pattern), [["abc"]], "{source}");
                let checked = query.matches_document(&doc).unwrap();
                assert_eq!(raw[0].captures[0].node_id, checked[0].captures[0].node_id);
                assert!(checked_text(&doc, "(Payload value: (num @n)*)").is_empty());
            } else {
                assert!(raw.is_empty());
                assert!(checked_text(&doc, "(Payload value: (num @n)+)").is_empty());
            }
        }
    }
}
