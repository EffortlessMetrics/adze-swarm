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
    let first_follow = FirstFollowSets::compute(&grammar).expect("fixture FIRST/FOLLOW");
    let table = build_lr1_automaton(&grammar, &first_follow).expect("fixture LR(1) table");
    let table = with_generated_fields(&grammar, table);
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
