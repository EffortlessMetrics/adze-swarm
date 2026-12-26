//! Exercise the public converter across the field namespace, separately
//! from downstream ABI limits on the number of children in one production.
use adze_ir::{FieldId, RuleId};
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
