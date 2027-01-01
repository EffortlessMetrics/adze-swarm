use super::*;
use adze_ir::GrammarError;

/// One rule with the single field `left`, needing two symbols.
fn one_field() -> GrammarJs {
    let mut source = GrammarJs::new("limits".into());
    let value = "x".into();
    let field = JsRule::Field {
        name: "left".into(),
        content: Box::new(JsRule::String { value }),
    };
    source.rules.insert("root".into(), field);
    source
}

/// Lower [`one_field`] after `prepare` used up part of an ID range.
fn lower_from(prepare: impl FnOnce(&mut Lowering<'_>)) -> Result<Grammar> {
    let source = one_field();
    let mut lowering = Lowering::new(&source);
    prepare(&mut lowering);
    lowering.run("root", &NamedPrecedences::default())?;
    Ok(lowering.grammar)
}

fn assert_mentions(error: &anyhow::Error, facts: &[&str]) {
    let message = format!("{error:#}");
    for fact in facts {
        assert!(message.contains(fact), "{message}");
    }
}

#[test]
fn test_symbol_limit_is_exact_and_typed() {
    let last = usize::from(u16::MAX);
    let grammar = lower_from(|lowering| lowering.next_symbol = last - 1).unwrap();
    assert!(grammar.rule_names.contains_key(&SymbolId(u16::MAX - 1)));
    assert!(grammar.tokens.contains_key(&SymbolId(u16::MAX)));

    let error = lower_from(|lowering| lowering.next_symbol = last).unwrap_err();
    assert!(matches!(
        error.downcast_ref(),
        Some(GrammarError::SymbolSpaceExhausted)
    ));
    assert_mentions(&error, &["limits", "65536", "65535", "EOF"]);
}

#[test]
fn test_production_limit_is_exact_and_typed() {
    let last = usize::from(u16::MAX);
    let grammar = lower_from(|lowering| lowering.rule_count = last).unwrap();
    let rule = grammar.all_rules().next().unwrap();
    assert_eq!(rule.production_id, ProductionId(u16::MAX));

    let error = lower_from(|lowering| lowering.rule_count = last + 1).unwrap_err();
    assert!(matches!(
        error.downcast_ref(),
        Some(GrammarError::RuleSpaceExhausted)
    ));
    assert_mentions(&error, &["limits", "65537", "65536"]);
}

#[test]
fn test_field_limit_is_exact_and_typed() {
    let fill = |lowering: &mut Lowering<'_>, count: usize| {
        for index in 0..count {
            lowering.field(&format!("field_{index}")).unwrap();
        }
    };
    let last = usize::from(u16::MAX);
    let grammar = lower_from(|lowering| fill(lowering, last)).unwrap();
    assert_eq!(grammar.fields[&FieldId(u16::MAX)], "left");
    // A name that already has an ID needs no new one.
    lower_from(|lowering| {
        fill(lowering, last);
        lowering.field("left").unwrap();
    })
    .unwrap();

    let error = lower_from(|lowering| fill(lowering, last + 1)).unwrap_err();
    let limit = error.downcast_ref::<FieldSpaceExhausted>().unwrap();
    assert_eq!((limit.requested, limit.maximum), (last + 2, last + 1));
    assert_mentions(&error, &["limits", "FieldId"]);
}

#[test]
fn test_copied_children_count_towards_the_expansion_limit() {
    let text = |value: &str| JsRule::String {
        value: value.into(),
    };
    let mut members = vec![text("x"); 40];
    members.extend((0..6).map(|_| JsRule::Choice {
        members: vec![text("a"), text("b")],
    }));
    let mut source = GrammarJs::new("copies".into());
    source.rules.insert("root".into(), JsRule::Seq { members });
    // Far fewer than a thousand expressions, but thousands of copies.
    let lower = |used| {
        let mut lowering = Lowering::new(&source);
        lowering.expansions = used;
        lowering.run("root", &NamedPrecedences::default())
    };
    assert!(lower(0).is_ok());
    let error = lower(MAX_EXPANSIONS - 200).unwrap_err();
    assert_mentions(&error, &["root", "expanded expressions"]);
}
