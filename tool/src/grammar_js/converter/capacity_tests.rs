use super::*;
use adze_ir::RuleId;

fn named_fields() -> GrammarJs {
    let mut source = GrammarJs::new("named_fields".into());
    for (rule, field, value) in [("a", "same", "a"), ("b", "same", "b"), ("c", "other", "c")] {
        source.rules.insert(
            rule.into(),
            JsRule::Seq {
                members: vec![JsRule::Field {
                    name: field.into(),
                    content: Box::new(JsRule::String {
                        value: value.into(),
                    }),
                }],
            },
        );
    }
    source
}

#[test]
fn symbol_exhaustion_has_a_typed_cause_and_reserved_eof_context() {
    let mut source = GrammarJs::new("symbol_boundary".into());
    source.rules.insert("root".into(), JsRule::Blank);
    source.extras.push(JsRule::String { value: "#".into() });
    let mut converter = GrammarJsConverter::new(source);
    converter.next_symbol_id = usize::from(u16::MAX);
    let error = converter.convert().unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<adze_ir::GrammarError>(),
            Some(adze_ir::GrammarError::SymbolSpaceExhausted)
        ),
        "{error:#}"
    );
    let message = format!("{error:#}");
    for fact in ["symbol_boundary", "65536", "65535", "EOF"] {
        assert!(message.contains(fact), "{message}");
    }
}

#[test]
fn field_exhaustion_reports_requested_and_allowed_counts() {
    let mut converter = GrammarJsConverter::new(named_fields());
    converter.next_field_id = usize::from(u16::MAX);
    let error = converter.convert().unwrap_err();
    let limit = error.downcast_ref::<FieldSpaceExhausted>().unwrap();
    assert_eq!(limit.requested, 65537);
    assert_eq!(limit.maximum, 65536);
    let message = format!("{error:#}");
    for fact in ["named_fields", "65537", "65536", "FieldId"] {
        assert!(message.contains(fact), "{message}");
    }
}

#[test]
fn repeated_metadata_is_reused_while_distinct_fields_keep_their_identity() {
    let grammar = GrammarJsConverter::new(named_fields()).convert().unwrap();
    grammar.validate().unwrap();
    assert_eq!(grammar.fields[&FieldId(0)], "same");
    assert_eq!(grammar.fields[&FieldId(1)], "other");
    let rules: Vec<_> = grammar.all_rules().collect();
    let [left, right, other] = rules.as_slice() else {
        panic!("expected three rules")
    };
    assert_ne!(left.rhs, right.rhs);
    assert_eq!(left.fields, [(FieldId(0), 0)]);
    assert_eq!(left.fields, right.fields);
    assert_eq!(other.fields, [(FieldId(1), 0)]);
    assert_eq!(left.production_id, right.production_id);
    assert_ne!(left.production_id, other.production_id);
    assert_eq!(grammar.production_ids.len(), 3);
    for (index, rule) in rules.iter().enumerate() {
        assert_eq!(
            grammar.production_ids[&RuleId(index as u16)],
            rule.production_id
        );
    }
}

#[test]
fn shared_metadata_does_not_consume_the_last_production_slot_twice() {
    let mut source = named_fields();
    source.rules.shift_remove("c").unwrap();
    let mut converter = GrammarJsConverter::new(source);
    converter.next_production_id = usize::from(u16::MAX);
    let grammar = converter.convert().unwrap();
    assert_eq!(grammar.production_ids.len(), 2);
    assert!(
        grammar
            .production_ids
            .values()
            .all(|id| *id == ProductionId(u16::MAX))
    );
}

#[test]
fn reserved_eof_is_never_issued_and_refusal_does_not_advance_the_counter() {
    let mut converter = GrammarJsConverter::new(named_fields());
    converter.next_symbol_id = usize::from(u16::MAX);
    assert_eq!(converter.alloc_symbol_id().unwrap(), SymbolId(u16::MAX));
    for _ in 0..2 {
        let error = converter.alloc_symbol_id().unwrap_err();
        assert!(matches!(
            error.downcast_ref::<adze_ir::GrammarError>(),
            Some(adze_ir::GrammarError::SymbolSpaceExhausted)
        ));
        assert_eq!(converter.next_symbol_id, 65536);
    }
    converter.next_symbol_id = 0;
    assert!(converter.alloc_symbol_id().is_err());
}

#[test]
fn last_syntax_slot_and_last_distinct_metadata_slot_fail_independently() {
    let mut source = named_fields();
    for distinct in [true, false] {
        if !distinct {
            source.rules.shift_remove("c").unwrap();
        }
        let mut converter = GrammarJsConverter::new(source.clone());
        converter.next_production_id = usize::from(u16::MAX);
        converter.rule_count = if distinct { 65534 } else { 65535 };
        let error = converter.convert().unwrap_err();
        let cause = error.downcast_ref::<adze_ir::GrammarError>();
        let expected = if distinct {
            assert!(
                matches!(cause, Some(adze_ir::GrammarError::ProductionSpaceExhausted)),
                "{error:#}"
            );
            "ProductionId"
        } else {
            assert!(
                matches!(cause, Some(adze_ir::GrammarError::RuleSpaceExhausted)),
                "{error:#}"
            );
            "RuleId"
        };
        let message = error.to_string();
        for fact in ["named_fields", "65537", "65536", expected] {
            assert!(message.contains(fact), "{message}");
        }
    }
}

#[test]
fn nested_blank_requires_a_syntax_slot_even_if_the_rule_has_no_fields() {
    let mut source = GrammarJs::new("nested_limit".into());
    source.rules.insert(
        "root".into(),
        JsRule::Seq {
            members: vec![JsRule::Choice {
                members: vec![JsRule::Blank, JsRule::String { value: "a".into() }],
            }],
        },
    );
    let mut converter = GrammarJsConverter::new(source);
    converter.rule_count = 65536;
    let error = converter.convert().unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<adze_ir::GrammarError>(),
            Some(adze_ir::GrammarError::RuleSpaceExhausted)
        ),
        "{error:#}"
    );
}

#[test]
fn field_position_is_part_of_the_metadata_key() {
    let mut source = named_fields();
    let JsRule::Seq { members } = source.rules.get_mut("b").unwrap() else {
        panic!("expected sequence");
    };
    members.insert(0, JsRule::String { value: "!".into() });
    let grammar = GrammarJsConverter::new(source.clone()).convert().unwrap();
    let rules: Vec<_> = grammar.all_rules().collect();
    assert_eq!(rules[1].fields, [(FieldId(0), 1)]);
    assert_ne!(rules[0].production_id, rules[1].production_id);
    let again = GrammarJsConverter::new(source).convert().unwrap();
    assert_eq!(grammar.rules, again.rules);
    assert_eq!(grammar.fields, again.fields);
    assert_eq!(grammar.production_ids, again.production_ids);
}
