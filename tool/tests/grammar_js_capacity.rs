//! Exercise the public converter across the field namespace, separately
//! from downstream ABI limits on the number of children in one production.
use adze_ir::{Associativity, FieldId, GrammarError, PrecedenceKind, ProductionId, RuleId};
use adze_tool::grammar_js::{GrammarJs, GrammarJsConverter, Rule, converter::FieldSpaceExhausted};

#[cfg(feature = "build_parsers")]
fn check_c_parser(grammar: &serde_json::Value, name: &str) {
    let (actual, parser) =
        tree_sitter_generate::generate_parser_for_grammar(&grammar.to_string(), Some((0, 25, 1)))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(actual, name);
    assert!(parser.contains(&format!("tree_sitter_{name}(")));
}

#[cfg(feature = "build_parsers")]
#[test]
fn shared_named_leaf_wrappers_generate_c_parsers() {
    use serde_json::json;
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../example/src/fielded_cardinality_contract.rs");
    let grammars = adze_tool::generate_grammars(&file).unwrap();
    for (name, conflicts) in [
        (
            "shared_regex",
            json!([["Choice_Number_value", "Choice_Word_value"]]),
        ),
        (
            "shared_literal_roles",
            json!([["Choice_A_value", "Choice_B_value"]]),
        ),
        ("shared_leaf_kind", json!(null)),
    ] {
        let grammar = grammars.iter().find(|g| g["name"] == name).unwrap();
        check_c_parser(grammar, name);
        assert_eq!(grammar["conflicts"], conflicts, "{name}");
    }
}

#[cfg(feature = "build_parsers")]
#[test]
fn c_conflicts_follow_identical_reductions_across_field_groups() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("lib.rs");
    std::fs::write(
        &file,
        r#"
        #[adze::grammar("two_groups")]
        mod two_groups {
            #[adze::language]
            pub enum Choice {
                A { #[adze::leaf(pattern = "[0-9]+")] value: () },
                B { #[adze::leaf(pattern = "[0-9]+")] value: () },
                C { #[adze::leaf(pattern = "[0-9]+")] number: () },
                D { #[adze::leaf(pattern = "[0-9]+")] number: () },
                E { #[adze::leaf(text = "x")] value: () },
                F { #[adze::leaf(text = "x")] value: () },
                G { #[adze::leaf(pattern = "[0-9]+")] other: () },
                H(#[adze::leaf(pattern = "[0-9]+")] ()),
            }
        }
    "#,
    )
    .unwrap();
    let grammar = adze_tool::generate_grammars(&file).unwrap().remove(0);
    check_c_parser(&grammar, "two_groups");
    assert_eq!(
        grammar["conflicts"],
        serde_json::json!([
            [
                "Choice_A_value",
                "Choice_B_value",
                "Choice_C_number",
                "Choice_D_number",
                "Choice_G_other",
                "Choice"
            ],
            ["Choice_E_value", "Choice_F_value"],
        ])
    );
}

#[cfg(feature = "build_parsers")]
#[test]
fn shared_display_name_keeps_the_word_lexical() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../example/src/fielded_cardinality_contract.rs");
    let grammars = adze_tool::generate_grammars(&file).unwrap();
    let json = grammars
        .iter()
        .find(|g| g["name"] == "shared_word")
        .unwrap();
    assert_eq!(json["word"], "Choice_Id_value");
    check_c_parser(json, "shared_word");
    let grammar = GrammarJsConverter::new(adze_tool::grammar_js::from_json(json).unwrap())
        .convert()
        .unwrap();
    let id = grammar.find_symbol_by_name("Choice_Id_value").unwrap();
    let marker = grammar.find_symbol_by_name("Choice_Marker_value").unwrap();
    assert_eq!(grammar.word_token_symbol(), Some(id));
    let word = grammar.wrapper_token_for(id).unwrap();
    assert_ne!(word, grammar.wrapper_token_for(marker).unwrap());
    assert_eq!(
        grammar.tokens[&word].pattern,
        adze_ir::TokenPattern::Regex("[a-z]+".into())
    );
}

#[cfg(feature = "build_parsers")]
#[test]
fn c_conflicts_do_not_depend_on_the_order_of_referenced_leaf_types() {
    let ty = r#"struct X(#[adze::leaf(text = "x")] ());"#;
    let choice = r#"
        #[adze::language]
        pub enum Choice {
            A { #[adze::leaf(text = "x")] value: () },
            B { #[adze::leaf(text = "x")] value: () },
            C { other: X },
        }
    "#;
    for (first, last) in [(ty, choice), (choice, ty)] {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("lib.rs");
        std::fs::write(
            &file,
            format!(r#"#[adze::grammar("ref_order")] mod m {{ {first} {last} }}"#),
        )
        .unwrap();
        let grammar = adze_tool::generate_grammars(&file).unwrap().remove(0);
        check_c_parser(&grammar, "ref_order");
        assert_eq!(
            grammar["conflicts"],
            serde_json::json!([["Choice_A_value", "Choice_B_value", "X"]])
        );
    }
}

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
fn singleton_sequences_keep_their_declared_inline_token_names() {
    use adze_tool::grammar_js::from_json;
    for (kind, value, token) in [("STRING", "x", "\"x\""), ("PATTERN", "[0-9]+", "/[0-9]+/")] {
        let input = serde_json::json!({
            "name":"legacy",
            "rules":{"root":{"type":"SEQ","members":[{"type":kind, "value":value}]}},
            "wrapper_token_relations":{"root":token}
        });
        let grammar = GrammarJsConverter::new(from_json(&input).unwrap())
            .convert()
            .unwrap();
        let owner = grammar.find_symbol_by_name("root").unwrap();
        let id = grammar.wrapper_token_for(owner).unwrap();
        assert_eq!(grammar.tokens[&id].name, token);
        assert_eq!(
            grammar.rules[&owner][0].rhs,
            [adze_ir::Symbol::Terminal(id)]
        );
    }
}

#[test]
fn singleton_fields_of_named_types_never_rewrite_their_type_declarations() {
    use adze_tool::grammar_js::from_json;
    let types = r#"
        struct X(#[adze::leaf(text="x")] ());
        struct Y(#[adze::leaf(text="x")] ());
    "#;
    for variants in [
        "enum Other { A { value: X }, B { value: Y } }",
        "enum Other { A { #[adze::leaf(transform = |_| X(()))] value: X }, B { #[adze::leaf(transform = |_| Y(()))] value: Y } }",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("lib.rs");
        for (first, second) in [(types, variants), (variants, types)] {
            std::fs::write(
                &source,
                format!(
                    r#"
            #[adze::grammar("order")]
            mod order {{
                {first}
                {second}
                #[adze::language]
                struct Root {{ head: X }}
            }}
        "#
                ),
            )
            .unwrap();
            let generated = adze_tool::generate_grammars(&source).unwrap();
            let json = &generated[0];
            for ty in ["X", "Y"] {
                assert_eq!(json["rules"][ty]["type"], "STRING", "{json}");
            }
            let grammar = GrammarJsConverter::new(from_json(json).unwrap())
                .convert()
                .unwrap();
            let owner = grammar.find_symbol_by_name("Root").unwrap();
            let x = grammar.find_symbol_by_name("X").unwrap();
            assert_eq!(
                grammar.rules[&owner][0].rhs,
                [adze_ir::Symbol::Terminal(
                    grammar.wrapper_token_for(x).unwrap()
                )]
            );
        }
    }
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
fn direct_nested_fields_are_refused_instead_of_hoisting_the_inner_name() {
    for name in ["outer", "inner"] {
        let mut source = GrammarJs::new("nested".into());
        source.rules.insert(
            "root".into(),
            Rule::Field {
                name: "outer".into(),
                content: Box::new(field(name, "x")),
            },
        );
        let error = GrammarJsConverter::new(source).convert().unwrap_err();
        let report = format!("{error:#}");
        for fact in ["unsupported nested FIELD", name, "nested"] {
            assert!(report.contains(fact), "{report}");
        }
    }
}
#[test]
fn direct_repetition_reports_multiple_field_occurrences() {
    for required in [true, false] {
        let mut source = GrammarJs::new("list".into());
        let content = Box::new(field("item", "x"));
        let repeat = if required {
            Rule::Repeat1 { content }
        } else {
            Rule::Repeat { content }
        };
        source.rules.insert(
            "root".into(),
            Rule::Seq {
                members: vec![
                    Rule::String { value: "[".into() },
                    repeat,
                    Rule::String { value: "]".into() },
                ],
            },
        );
        let grammar = GrammarJsConverter::new(source).convert().unwrap();
        let root = grammar.find_symbol_by_name("root").unwrap();
        let facts = adze_tablegen::field_schema::field_semantics_for_grammar(&grammar);
        let item = &facts[&root]["item"];
        assert_eq!(item.required, required);
        assert!(item.multiple, "{item:?}");
        assert_eq!(item.targets.len(), 1);
    }
}

#[test]
fn precedence_wrapped_equal_tokens_keep_both_explicit_wrapper_targets() {
    let wrapped = |name: &str| Rule::Field {
        name: "v".into(),
        content: Box::new(Rule::Symbol { name: name.into() }),
    };
    let left = |rule| Rule::PrecLeft {
        value: 1,
        content: Box::new(rule),
    };
    for members in [
        vec![
            wrapped("A"),
            Rule::PrecDynamic {
                value: 2,
                content: Box::new(wrapped("B")),
            },
        ],
        vec![
            left(wrapped("A")),
            left(Rule::Prec {
                value: 2,
                content: Box::new(wrapped("B")),
            }),
        ],
    ] {
        let mut source = GrammarJs::new("collisions".into());
        source.rules.insert("root".into(), Rule::Choice { members });
        for name in ["A", "B"] {
            source
                .wrapper_token_relations
                .insert(name.into(), "x".into());
            source
                .rules
                .insert(name.into(), Rule::String { value: "x".into() });
        }
        let grammar = GrammarJsConverter::new(source).convert().unwrap();
        let id = |name| grammar.find_symbol_by_name(name).unwrap();
        let alternatives = &grammar.rules[&id("root")];
        assert_eq!(alternatives.len(), 2);
        for (rule, name) in alternatives.iter().zip(["A", "B"]) {
            assert_eq!(rule.fields, [(FieldId(0), 0)]);
            assert_eq!(rule.rhs, [adze_ir::Symbol::NonTerminal(id(name))]);
        }
        if alternatives[0].precedence.is_some() {
            assert!(
                alternatives
                    .iter()
                    .all(|rule| rule.associativity == Some(Associativity::Left))
            );
        }
    }
}

fn named(name: &str) -> Rule {
    Rule::Symbol { name: name.into() }
}

fn bind(name: &str, rule: Rule) -> Rule {
    Rule::Field {
        name: name.into(),
        content: Box::new(rule),
    }
}

fn dynamic(body: Rule) -> Rule {
    Rule::PrecDynamic {
        value: 2,
        content: Box::new(body),
    }
}

fn collisions(members: Vec<Rule>) -> adze_ir::Grammar {
    with_wrappers(Rule::Choice { members })
}

fn with_wrappers(root: Rule) -> adze_ir::Grammar {
    let mut source = GrammarJs::new("collisions".into());
    source.rules.insert("root".into(), root);
    for name in ["A", "B"] {
        source
            .wrapper_token_relations
            .insert(name.into(), "x".into());
        source
            .rules
            .insert(name.into(), Rule::String { value: "x".into() });
    }
    GrammarJsConverter::new(source).convert().unwrap()
}

#[test]
fn field_identity_survives_precedence_on_both_sides_of_field() {
    let grammar = collisions(vec![
        bind("v", named("A")),
        dynamic(bind(
            "v",
            Rule::Prec {
                value: 1,
                content: Box::new(named("B")),
            },
        )),
    ]);
    let id = |name| grammar.find_symbol_by_name(name).unwrap();
    let rules = &grammar.rules[&id("root")];
    assert_eq!(rules.len(), 2, "{rules:?}");
    for (rule, name) in rules.iter().zip(["A", "B"]) {
        assert_eq!(rule.fields, [(FieldId(0), 0)]);
        assert_eq!(rule.rhs, [adze_ir::Symbol::NonTerminal(id(name))]);
    }

    let grammar = collisions(vec![dynamic(named("A")), dynamic(named("B"))]);
    let id = |name| grammar.find_symbol_by_name(name).unwrap();
    let rules = &grammar.rules[&id("root")];
    assert_eq!(rules.len(), 2, "{rules:?}");
    for (rule, name) in rules.iter().zip(["A", "B"]) {
        assert!(rule.fields.is_empty());
        assert_eq!(rule.rhs, [adze_ir::Symbol::NonTerminal(id(name))]);
    }
}

#[test]
fn field_identity_is_local_to_one_label_and_distinct_wrappers() {
    let grammar = collisions(vec![
        bind("v", named("A")),
        dynamic(bind("v", named("B"))),
        bind("other", named("A")),
    ]);
    let id = |name| grammar.find_symbol_by_name(name).unwrap();
    let rules = &grammar.rules[&id("root")];
    assert_eq!(rules.len(), 3);
    assert_eq!(rules[0].rhs, [adze_ir::Symbol::NonTerminal(id("A"))]);
    assert_eq!(rules[1].rhs, [adze_ir::Symbol::NonTerminal(id("B"))]);
    assert_eq!(rules[2].fields, [(FieldId(1), 0)]);
    assert!(
        matches!(&rules[2].rhs[..], [adze_ir::Symbol::Terminal(_)]),
        "{rules:?}"
    );

    let grammar = collisions(vec![bind("v", named("A")), bind("v", named("A"))]);
    let rules = &grammar.rules[&grammar.find_symbol_by_name("root").unwrap()];
    assert_eq!(rules.len(), 1);
    assert!(
        matches!(&rules[0].rhs[..], [adze_ir::Symbol::Terminal(_)]),
        "{rules:?}"
    );
}

#[test]
fn field_identity_in_repeats_does_not_add_an_unfielded_grant() {
    use adze_tablegen::field_schema::{child_semantics_for_grammar, field_semantics_for_grammar};
    for required in [true, false] {
        for bound in [true, false] {
            let mut source = GrammarJs::new("word_list".into());
            let word = named("word");
            let content = Box::new(if bound { bind("item", word) } else { word });
            let repeat = if required {
                Rule::Repeat1 { content }
            } else {
                Rule::Repeat { content }
            };
            source.rules.insert(
                "root".into(),
                Rule::Seq {
                    members: vec![
                        Rule::String { value: "[".into() },
                        repeat,
                        Rule::String { value: "]".into() },
                    ],
                },
            );
            source.rules.insert(
                "word".into(),
                Rule::Seq {
                    members: vec![
                        Rule::String { value: "x".into() },
                        Rule::String { value: "y".into() },
                    ],
                },
            );
            let grammar = GrammarJsConverter::new(source).convert().unwrap();
            let root = grammar.find_symbol_by_name("root").unwrap();
            let word = grammar.find_symbol_by_name("word").unwrap();
            let fields = field_semantics_for_grammar(&grammar);
            let children = child_semantics_for_grammar(&grammar);
            assert_eq!(children.contains_key(&root), !bound, "{children:?}");
            let item = if bound {
                &fields[&root]["item"]
            } else {
                &children[&root]
            };
            assert_eq!(item.required, required);
            assert!(item.multiple);
            assert_eq!(item.targets, [adze_ir::Symbol::NonTerminal(word)]);
        }
    }
}

#[test]
fn field_identity_rejects_transparent_nested_labels_but_keeps_named_boundaries() {
    let inner = || Rule::Choice {
        members: vec![field("inner", "x"), field("inner", "y")],
    };
    for content in [
        inner(),
        dynamic(inner()),
        Rule::Seq {
            members: vec![inner()],
        },
        Rule::Repeat1 {
            content: Box::new(inner()),
        },
    ] {
        let mut source = GrammarJs::new("nested_choice".into());
        source.rules.insert(
            "root".into(),
            Rule::PrecLeft {
                value: 1,
                content: Box::new(bind("outer", content)),
            },
        );
        let error = GrammarJsConverter::new(source).convert().unwrap_err();
        let report = format!("{error:#}");
        for fact in ["unsupported nested FIELD", "inner", "nested_choice"] {
            assert!(report.contains(fact), "{report}");
        }
    }
    let mut source = GrammarJs::new("named_choice".into());
    source
        .rules
        .insert("root".into(), bind("outer", named("payload")));
    source.rules.insert("payload".into(), inner());
    let grammar = GrammarJsConverter::new(source).convert().unwrap();
    let id = |name| grammar.find_symbol_by_name(name).unwrap();
    let fields = adze_tablegen::field_schema::field_semantics_for_grammar(&grammar);
    assert_eq!(
        fields[&id("root")]["outer"].targets,
        [adze_ir::Symbol::NonTerminal(id("payload"))]
    );
    assert!(fields[&id("payload")]["inner"].required);
}

fn bracketed(rule: Rule) -> Rule {
    Rule::Seq {
        members: vec![
            Rule::String { value: "[".into() },
            rule,
            Rule::String { value: "]".into() },
        ],
    }
}

fn prec(rule: Rule) -> Rule {
    Rule::PrecLeft {
        value: 1,
        content: Box::new(rule),
    }
}

fn words(root: Rule) -> adze_ir::Grammar {
    let mut source = GrammarJs::new("mixed".into());
    source.rules.insert("root".into(), root);
    for (name, parts) in [("word", ["x", "y"]), ("other", ["z", "w"])] {
        source.rules.insert(
            name.into(),
            Rule::Seq {
                members: parts
                    .into_iter()
                    .map(|text| Rule::String { value: text.into() })
                    .collect(),
            },
        );
    }
    GrammarJsConverter::new(source).convert().unwrap()
}

#[test]
fn precedence_and_suffixes_distinguish_completed_rules_after_a_common_prefix() {
    use adze_ir::{PrecedenceKind, Symbol};
    let arm = |value, name| Rule::Prec {
        value,
        content: Box::new(bracketed(bind("v", named(name)))),
    };
    let literal = |value: &str| Rule::String {
        value: value.into(),
    };
    let other = Rule::Seq {
        members: vec![literal("["), literal("x"), literal("]"), literal("!")],
    };
    for members in [
        vec![arm(1, "A"), arm(2, "B")],
        vec![arm(1, "A"), arm(2, "B"), other.clone()],
        vec![other.clone(), arm(1, "A"), arm(2, "B")],
    ] {
        let count = members.len();
        let grammar = collisions(members);
        let rules = &grammar.rules[&grammar.find_symbol_by_name("root").unwrap()];
        assert_eq!(rules.len(), count);
        let terminal = &rules[0].rhs[1];
        assert!(matches!(terminal, Symbol::Terminal(_)), "{rules:?}");
        for rule in rules {
            assert_eq!(&rule.rhs[1], terminal);
        }
        let ranked: Vec<_> = rules
            .iter()
            .filter_map(|rule| {
                let rank = rule.precedence?;
                assert_eq!(rule.fields, [(FieldId(0), 1)]);
                Some(rank)
            })
            .collect();
        assert_eq!(
            ranked,
            [PrecedenceKind::Static(1), PrecedenceKind::Static(2)]
        );
    }

    // Even equal ranks must not split a prefix another arm needs.
    let grammar = collisions(vec![arm(1, "A"), arm(1, "B"), other]);
    let rules = &grammar.rules[&grammar.find_symbol_by_name("root").unwrap()];
    assert!(
        rules
            .iter()
            .all(|r| matches!(r.rhs[1], Symbol::Terminal(_)))
    );
}

#[test]
fn choice_slot_identity_on_a_later_child_survives_sequence_lowering() {
    let grammar = collisions(vec![
        bracketed(bind("v", named("A"))),
        bracketed(prec(bind("v", named("B")))),
    ]);
    let id = |name| grammar.find_symbol_by_name(name).unwrap();
    let rules = &grammar.rules[&id("root")];
    assert_eq!(rules.len(), 2, "{rules:?}");
    for (rule, name) in rules.iter().zip(["A", "B"]) {
        assert_eq!(rule.fields, [(FieldId(0), 1)]);
        assert_eq!(rule.rhs[1], adze_ir::Symbol::NonTerminal(id(name)));
    }
}

#[test]
fn choice_slot_identity_in_an_anonymous_choice() {
    for sequence in [false, true] {
        let arm = |name| {
            let item = bind("v", named(name));
            if sequence { bracketed(item) } else { item }
        };
        let grammar = with_wrappers(bracketed(Rule::Choice {
            members: vec![arm("A"), arm("B")],
        }));
        let id = |name| grammar.find_symbol_by_name(name).unwrap();
        let adze_ir::Symbol::NonTerminal(helper) = grammar.rules[&id("root")][0].rhs[1] else {
            panic!("missing choice helper")
        };
        let rules = &grammar.rules[&helper];
        assert_eq!(rules.len(), 2, "{rules:?}");
        let position = usize::from(sequence);
        for (rule, name) in rules.iter().zip(["A", "B"]) {
            assert_eq!(rule.fields, [(FieldId(0), position)]);
            assert_eq!(rule.rhs[position], adze_ir::Symbol::NonTerminal(id(name)));
        }
    }
}

#[test]
fn choice_slot_identity_when_one_field_owns_the_choice() {
    let grammar = with_wrappers(bind(
        "v",
        Rule::Choice {
            members: vec![named("A"), prec(named("B"))],
        },
    ));
    let id = |name| grammar.find_symbol_by_name(name).unwrap();
    let rules = &grammar.rules[&id("root")];
    assert_eq!(rules.len(), 2, "{rules:?}");
    for (rule, name) in rules.iter().zip(["A", "B"]) {
        assert_eq!(rule.fields, [(FieldId(0), 0)]);
        assert_eq!(rule.rhs, [adze_ir::Symbol::NonTerminal(id(name))]);
    }
}

#[test]
fn choice_slot_identity_unbound_child_is_optional_if_another_arm_has_only_a_field() {
    use adze_tablegen::field_schema::{child_semantics_for_grammar, field_semantics_for_grammar};
    for reverse in [true, false] {
        let mut members = vec![prec(bind("v", named("word"))), named("other")];
        if reverse {
            members.reverse();
        }
        let grammar = words(bracketed(Rule::Choice { members }));
        let id = |name| grammar.find_symbol_by_name(name).unwrap();
        let root = id("root");
        let fields = field_semantics_for_grammar(&grammar);
        let children = child_semantics_for_grammar(&grammar);
        for (facts, expected) in [(&fields[&root]["v"], "word"), (&children[&root], "other")] {
            assert!(!facts.required && !facts.multiple, "{facts:?}");
            assert_eq!(facts.targets, [adze_ir::Symbol::NonTerminal(id(expected))]);
        }
    }
}

#[test]
fn choice_slot_identity_optional_field_has_no_unbound_child_under_precedence() {
    use adze_tablegen::field_schema::{child_semantics_for_grammar, field_semantics_for_grammar};
    let seq = bracketed(Rule::Choice {
        members: vec![prec(bind("v", named("word"))), Rule::Blank],
    });
    for body in [
        seq.clone(),
        prec(seq.clone()),
        Rule::Choice { members: vec![seq] },
    ] {
        let grammar = words(body);
        let root = grammar.find_symbol_by_name("root").unwrap();
        let fields = field_semantics_for_grammar(&grammar);
        let field = &fields[&root]["v"];
        assert!(!field.required && !field.multiple, "{field:?}");
        assert_eq!(
            field.targets,
            [adze_ir::Symbol::NonTerminal(
                grammar.find_symbol_by_name("word").unwrap()
            )]
        );
        let children = child_semantics_for_grammar(&grammar);
        assert!(!children.contains_key(&root), "{children:?}");
        assert_eq!(grammar.optional_field_origins.len(), 1);
        let origin = &grammar.optional_field_origins[0];
        assert_eq!(origin.source_rule.owner, root);
        assert_eq!(origin.source_rule.alternative, 0);
        assert_eq!(origin.lowered_rhs_position, 1);
    }
}

#[test]
fn transparent_sequence_hoists_optional_field_only_once() {
    use adze_tablegen::field_schema::{child_semantics_for_grammar, field_semantics_for_grammar};
    for repeat in [false, true] {
        for bound in [false, true] {
            let word = named("word");
            let present = if bound { prec(bind("v", word)) } else { word };
            let seq = Rule::Seq {
                members: vec![
                    Rule::String { value: "!".into() },
                    Rule::Choice {
                        members: vec![present, Rule::Blank],
                    },
                ],
            };
            let inner = if repeat {
                Rule::Repeat1 {
                    content: Box::new(seq),
                }
            } else {
                seq
            };
            let grammar = words(bracketed(inner));
            let root = grammar.find_symbol_by_name("root").unwrap();
            let children = child_semantics_for_grammar(&grammar);
            let fields = field_semantics_for_grammar(&grammar);
            assert_eq!(children.contains_key(&root), !bound, "{children:?}");
            let v = fields.get(&root).and_then(|row| row.get("v"));
            assert_eq!(v.is_some(), bound, "{fields:?}");
            let facts = v.unwrap_or_else(|| &children[&root]);
            assert!(!facts.required);
            assert_eq!(facts.multiple, repeat, "{facts:?}");
            assert_eq!(
                facts.targets,
                [adze_ir::Symbol::NonTerminal(
                    grammar.find_symbol_by_name("word").unwrap()
                )]
            );
        }
    }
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

#[test]
fn parser_generation_refuses_ids_it_needs_for_eof_and_the_start() {
    use adze_ir::{Grammar, Rule, Symbol, SymbolId, Token, TokenPattern};
    use adze_tool::pure_rust_builder::{BuildOptions, build_parser};

    let build = |highest: u16| {
        let (root, word) = (SymbolId(1), SymbolId(highest));
        let mut grammar = Grammar::new("last_symbols".into());
        let pattern = TokenPattern::String("x".into());
        grammar.tokens.insert(
            word,
            Token {
                name: "word".into(),
                pattern,
                fragile: false,
            },
        );
        grammar.rule_names.insert(root, "root".into());
        grammar.add_rule(Rule {
            lhs: root,
            rhs: vec![Symbol::Terminal(word)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        let temp = tempfile::tempdir().unwrap();
        build_parser(
            grammar,
            BuildOptions {
                out_dir: temp.path().display().to_string(),
                emit_artifacts: false,
                compress_tables: true,
            },
        )
    };
    build(u16::MAX - 2).unwrap();
    for highest in [u16::MAX - 1, u16::MAX] {
        let error = build(highest).unwrap_err();
        assert!(
            matches!(
                error.downcast_ref::<GrammarError>(),
                Some(GrammarError::SymbolSpaceExhausted)
            ),
            "{error:#}"
        );
        let text = format!("{error:#}");
        for part in ["last_symbols", &highest.to_string(), "maximum 65533"] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
}
