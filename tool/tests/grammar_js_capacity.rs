//! Exercise the public converter across the field namespace, separately
//! from downstream ABI limits on the number of children in one production.
use adze_ir::{Associativity, FieldId, GrammarError, PrecedenceKind, ProductionId, RuleId};
use adze_tool::grammar_js::{GrammarJs, GrammarJsConverter, Rule, converter::FieldSpaceExhausted};

fn source(tail: &str) -> GrammarJs {
    let field = |name: String| Rule::Field {
        name,
        content: Box::new(Rule::String { value: "x".into() }),
    };
    let mut members: Vec<_> = (0..=u16::MAX)
        .map(|id| field(format!("f{id:05}")))
        .collect();
    members.push(field(tail.into()));
    let mut grammar = GrammarJs::new("field_boundary".into());
    grammar.rules.insert("root".into(), Rule::Seq { members });
    grammar
}

#[test]
fn full_field_domain_accepts_reuse_and_rejects_a_distinct_name() {
    let count = usize::from(u16::MAX) + 1;
    let grammar = GrammarJsConverter::new(source("f00000")).convert().unwrap();
    assert_eq!(grammar.fields.len(), count);
    assert_eq!(grammar.fields[&FieldId(0)], "f00000");
    assert_eq!(grammar.fields[&FieldId(u16::MAX)], "f65535");
    let rule = grammar.all_rules().next().unwrap();
    assert_eq!(grammar.production_ids[&RuleId(0)], rule.production_id);
    assert_eq!(rule.fields.len(), count + 1);
    assert_eq!(rule.fields[0], (FieldId(0), 0));
    assert_eq!(rule.fields[count - 1], (FieldId(u16::MAX), count - 1));
    assert_eq!(rule.fields[count], (FieldId(0), count));
    drop(grammar);

    let error = GrammarJsConverter::new(source("f65536"))
        .convert()
        .unwrap_err();
    let capacity = error.downcast_ref::<FieldSpaceExhausted>().unwrap();
    assert_eq!(capacity.grammar, "field_boundary");
    assert_eq!((capacity.requested, capacity.maximum), (count + 1, count));
    let report = format!("{error:#}");
    for word in ["field_boundary", "FieldId", "65537", "65536"] {
        assert!(report.contains(word), "{report}");
    }
}

fn field(name: &str, value: &str) -> Rule {
    Rule::Field {
        name: name.into(),
        content: Box::new(Rule::String {
            value: value.into(),
        }),
    }
}

fn left(name: &str) -> Rule {
    Rule::PrecLeft {
        value: 1,
        content: Box::new(field(name, "x")),
    }
}

#[test]
fn precedence_does_not_bypass_field_capacity() {
    let mut full = source("f00000");
    full.rules.insert("last".into(), left("f65536"));
    let Err(error) = GrammarJsConverter::new(full).convert() else {
        panic!("field under precedence was silently discarded");
    };
    let capacity = error.downcast_ref::<FieldSpaceExhausted>().unwrap();
    assert_eq!((capacity.requested, capacity.maximum), (65537, 65536));
}

#[test]
fn javascript_and_tree_sitter_json_keep_the_precedence_field() {
    use adze_tool::grammar_js::{GrammarJsParserV3, from_json, parse_grammar_js_v2};
    let source = r#"module.exports = grammar({
        name: 'wrapped',
        rules: { root: $ => prec.left(1, field('left', 'x')) }
    });"#;
    let json = serde_json::json!({"name":"wrapped", "rules":{
        "root":{"type":"PREC_LEFT","value":1,"content":{
            "type":"FIELD","name":"left","content":{"type":"STRING","value":"x"}
        }}
    }});
    for (path, input) in [
        ("v2", parse_grammar_js_v2(source)),
        ("v3", GrammarJsParserV3::new(source.into()).parse()),
        ("JSON", from_json(&json)),
    ] {
        let grammar = input
            .and_then(|g| GrammarJsConverter::new(g).convert())
            .unwrap_or_else(|err| panic!("{path}: {err:#}"));
        grammar.validate().unwrap();
        let rule = grammar.all_rules().next().unwrap();
        assert_eq!(rule.fields, [(FieldId(0), 0)], "{path}");
        assert_eq!(grammar.fields[&FieldId(0)], "left", "{path}");
        assert_eq!(rule.precedence, Some(PrecedenceKind::Static(1)), "{path}");
        assert_eq!(rule.associativity, Some(Associativity::Left), "{path}");
    }
}

#[test]
fn wrappers_keep_fields_on_their_physical_child() {
    let mut source = GrammarJs::new("wrapped_fields".into());
    source.rules.insert("top".into(), left("z"));
    source.rules.insert(
        "seq".into(),
        Rule::Seq {
            members: vec![Rule::String { value: "y".into() }, left("a")],
        },
    );
    source.rules.insert(
        "many".into(),
        Rule::Repeat {
            content: Box::new(field("z", "x")),
        },
    );
    source.rules.insert(
        "some".into(),
        Rule::Repeat1 {
            content: Box::new(field("z", "x")),
        },
    );
    let grammar = GrammarJsConverter::new(source).convert().unwrap();
    let rules = |name: &str| {
        let (id, _) = grammar.rule_names.iter().find(|(_, n)| *n == name).unwrap();
        &grammar.rules[id]
    };
    let top = &rules("top")[0];
    assert_eq!(top.fields, [(FieldId(0), 0)]);
    assert_eq!(top.precedence, Some(PrecedenceKind::Static(1)));
    assert_eq!(top.associativity, Some(Associativity::Left));
    assert_eq!(rules("seq")[0].fields, [(FieldId(1), 1)]);
    assert!(rules("many")[0].fields.is_empty());
    assert_eq!(rules("many")[1].fields, [(FieldId(0), 1)]);
    assert_eq!(rules("some")[0].fields, [(FieldId(0), 0)]);
    assert_eq!(rules("some")[1].fields, [(FieldId(0), 1)]);
    assert_eq!(rules("some")[0].production_id, top.production_id);
    assert_ne!(rules("some")[1].production_id, top.production_id);
    grammar.validate().unwrap();
}

#[test]
fn nested_field_bindings_keep_independent_owners() {
    let mut source = GrammarJs::new("nested".into());
    source.rules.insert(
        "root".into(),
        Rule::Field {
            name: "outer".into(),
            content: Box::new(field("inner", "x")),
        },
    );
    let grammar = GrammarJsConverter::new(source).convert().unwrap();
    grammar.validate().unwrap();
    let (root, _) = grammar
        .rule_names
        .iter()
        .find(|(_, name)| *name == "root")
        .unwrap();
    let owner = &grammar.rules[root][0];
    assert_eq!(owner.fields, [(FieldId(0), 0)]);
    let [adze_ir::Symbol::NonTerminal(nested)] = owner.rhs.as_slice() else {
        panic!("expected a separate owner for the nested field");
    };
    assert_eq!(grammar.rules[nested][0].fields, [(FieldId(1), 0)]);
    assert_eq!(grammar.fields[&FieldId(0)], "outer");
    assert_eq!(grammar.fields[&FieldId(1)], "inner");
}

fn all_slots(tail: Option<Rule>) -> GrammarJs {
    let mut source = GrammarJs::new("syntax_boundary".into());
    // Keep each LHS small, so duplicate detection stays linear overall.
    for id in (0..=u16::MAX).step_by(2) {
        let mut members = vec![
            field(&format!("f{id:05}"), "x"),
            field(&format!("f{:05}", id + 1), "y"),
        ];
        if id == u16::MAX - 1 {
            members.push(members[1].clone());
        }
        source
            .rules
            .insert(format!("r{id:05}"), Rule::Choice { members });
    }
    if let Some(rule) = tail {
        source.rules.insert("tail".into(), rule);
    }
    source
}

#[test]
fn full_rule_domain_distinguishes_shared_and_distinct_production_limits() {
    let import = |tail| GrammarJsConverter::new(all_slots(tail)).convert();
    let grammar = import(None).unwrap();
    assert_eq!(grammar.production_ids.len(), 65536);
    assert_eq!(
        grammar.production_ids[&RuleId(u16::MAX)],
        ProductionId(u16::MAX)
    );
    assert_eq!(
        grammar.all_rules().last().unwrap().fields,
        [(FieldId(u16::MAX), 0)]
    );
    drop(grammar);
    let reused = import(Some(field("f00000", "x"))).unwrap_err();
    assert!(
        matches!(
            reused.downcast_ref::<GrammarError>(),
            Some(GrammarError::RuleSpaceExhausted)
        ),
        "{reused:#}"
    );
    let distinct = import(Some(Rule::Blank)).unwrap_err();
    assert!(
        matches!(
            distinct.downcast_ref::<GrammarError>(),
            Some(GrammarError::ProductionSpaceExhausted)
        ),
        "{distinct:#}"
    );
}
