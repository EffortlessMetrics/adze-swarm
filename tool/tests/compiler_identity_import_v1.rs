//! Imported grammar JSON/grammar.js preserves explicit compiler identity (#862 PR3).

use adze_ir::{Symbol, TokenPattern};
use adze_tool::grammar_js::{GrammarJsConverter, GrammarJsParserV3, from_json};
use serde_json::json;

/// A text wins a tie with a pattern of the same length, also in `token(...)`.
const TEXT_PRIORITY: i16 = 2;

#[test]
fn imported_json_without_start_symbol_uses_first_rule_in_ir() {
    let value = json!({
        "name": "imported",
        "rules": {
            "source_file": {
                "type": "SYMBOL",
                "name": "expression"
            },
            "expression": {
                "type": "PATTERN",
                "value": "\\d+"
            }
        }
    });

    let grammar_js = from_json(&value).expect("parse imported json");
    assert_eq!(grammar_js.start_symbol.as_deref(), Some("source_file"));

    let grammar = GrammarJsConverter::new(grammar_js)
        .convert()
        .expect("convert imported json");
    let start_id = grammar.explicit_start_symbol().expect("explicit start");
    assert_eq!(
        grammar.rule_names.get(&start_id),
        Some(&"source_file".to_string())
    );
}

#[test]
fn imported_json_preserves_explicit_start_symbol_in_ir() {
    let value = json!({
        "name": "adversarial",
        "start_symbol": "Root9",
        "rules": {
            "_helper": { "type": "PATTERN", "value": "\\s+" },
            "Root9": { "type": "SYMBOL", "name": "_helper" }
        }
    });

    let grammar_js = from_json(&value).expect("parse imported json");
    assert_eq!(grammar_js.start_symbol.as_deref(), Some("Root9"));

    let grammar = GrammarJsConverter::new(grammar_js)
        .convert()
        .expect("convert imported json");
    let start_id = grammar.explicit_start_symbol().expect("explicit start");
    assert_eq!(
        grammar.rule_names.get(&start_id),
        Some(&"Root9".to_string())
    );
}

#[test]
fn imported_json_pattern_wrapper_relations_survive_ir_conversion() {
    let value = json!({
        "name": "wrappers",
        "rules": {
            "source_file": { "type": "SYMBOL", "name": "identifier" },
            "identifier": { "type": "PATTERN", "value": "[a-z]+" }
        }
    });

    let grammar_js = from_json(&value).expect("parse imported json");
    assert_eq!(
        grammar_js
            .wrapper_token_relations
            .get("identifier")
            .map(String::as_str),
        Some("_/[a-z]+/")
    );

    let grammar = GrammarJsConverter::new(grammar_js)
        .convert()
        .expect("convert imported json");
    let identifier_id = grammar
        .find_symbol_by_name("identifier")
        .expect("identifier symbol");
    let token_id = grammar
        .wrapper_token_relations
        .get(&identifier_id)
        .copied()
        .expect("wrapper relation");
    assert_eq!(
        grammar
            .tokens
            .get(&token_id)
            .map(|token| token.name.as_str()),
        Some("_/[a-z]+/")
    );
}

#[test]
fn imported_grammar_js_records_first_rule_start_and_pattern_relations() {
    let content = r#"
        module.exports = grammar({
            name: "imported_js",
            rules: {
                source_file: $ => $.expression,
                expression: $ => /\d+/,
            },
        });
    "#;

    let mut parser = GrammarJsParserV3::new(content.to_string());
    let grammar_js = parser.parse().expect("parse grammar.js");

    assert_eq!(grammar_js.start_symbol.as_deref(), Some("source_file"));
    assert_eq!(
        grammar_js
            .wrapper_token_relations
            .get("expression")
            .map(String::as_str),
        Some("_/\\d+/")
    );

    let grammar = GrammarJsConverter::new(grammar_js)
        .convert()
        .expect("convert grammar.js");
    let start_id = grammar.explicit_start_symbol().expect("explicit start");
    assert_eq!(
        grammar.rule_names.get(&start_id),
        Some(&"source_file".to_string())
    );
}

#[test]
fn test_explicit_document_role_is_resolved_separately_from_analysis() {
    let value = json!({"name":"roles", "start_symbol":"analysis", "document_start_symbol":"document_owner", "rules":{
        "analysis":{"type":"STRING","value":"x"},
        "document_owner":{"type":"SYMBOL","name":"analysis"}
    }});
    let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
        .convert()
        .unwrap();
    assert_eq!(
        grammar.document_start_symbol,
        grammar.find_symbol_by_name("document_owner")
    );
    assert_ne!(
        grammar.document_start_symbol,
        grammar.explicit_start_symbol()
    );
}
#[test]
fn test_document_role_rejects_unknown_or_malformed_declaration() {
    let mut value = json!({"name":"roles", "start_symbol":"analysis", "document_start_symbol":"absent", "rules":{
        "analysis":{"type":"STRING","value":"x"}
    }});
    assert!(
        GrammarJsConverter::new(from_json(&value).unwrap())
            .convert()
            .is_err()
    );
    value["document_start_symbol"] = json!(42);
    assert!(from_json(&value).is_err());
}

#[test]
fn test_same_spelling_rule_and_token_retain_declared_start_and_document() {
    for entry_first in [true, false] {
        let entry = json!({"type":"SEQ","members":[{"type":"SYMBOL","name":"leaf"}]});
        let leaf = json!({"type":"STRING","value":"leaf"});
        let rules = if entry_first {
            json!({"source_file":entry, "leaf":leaf})
        } else {
            json!({"leaf":leaf, "source_file":entry})
        };
        let value = json!({
            "name":"same_spelling", "start_symbol":"source_file", "document_start_symbol":"leaf",
            "rules":rules, "inline":["leaf"], "supertypes":["leaf"],
            "conflicts":[["source_file","leaf"]]
        });
        let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
            .convert()
            .unwrap();
        let leaf = grammar.find_symbol_by_name("leaf").unwrap();
        let root = grammar.find_symbol_by_name("source_file").unwrap();
        let token = grammar.wrapper_token_for(leaf).unwrap();
        assert_ne!(token, leaf);
        assert_eq!(
            grammar.tokens[&token].pattern,
            TokenPattern::String("leaf".into())
        );
        for owner in [root, leaf] {
            assert_eq!(grammar.rules[&owner][0].rhs, [Symbol::Terminal(token)]);
            assert!(!grammar.tokens.contains_key(&owner));
        }
        assert_eq!(grammar.explicit_start_symbol(), Some(root));
        assert_eq!(grammar.document_start_symbol, Some(leaf));
        assert_eq!(grammar.inline_rules, [leaf]);
        assert_eq!(grammar.supertypes, [leaf]);
        assert_eq!(grammar.conflicts[0].symbols, [root, leaf]);
    }
}

#[test]
fn test_literal_matching_later_rule_does_not_redirect_its_definition() {
    let source = r#"module.exports = grammar({
        name: "clash",
        rules: {
            root: $ => "second",
            second: $ => "third",
            third: $ => "third",
        },
    });"#;
    let imported = GrammarJsParserV3::new(source.into()).parse().unwrap();
    let grammar = GrammarJsConverter::new(imported).convert().unwrap();
    let owner = |name| grammar.find_symbol_by_name(name).unwrap();
    let token = |name| grammar.wrapper_token_for(owner(name)).unwrap();
    assert_eq!(grammar.explicit_start_symbol(), Some(owner("root")));
    assert_ne!(token("root"), owner("second"));
    assert_eq!(token("second"), token("third"));
    for name in ["root", "second", "third"] {
        assert_eq!(
            grammar.rules[&owner(name)][0].rhs,
            [Symbol::Terminal(token(name))]
        );
        assert!(!grammar.tokens.contains_key(&owner(name)));
    }
}

#[test]
fn test_literals_cannot_capture_regex_or_synthetic_whitespace_identity() {
    let value = json!({
        "name":"lexical_names",
        "rules":{
            "digit":{"type":"PATTERN","value":"[0-9]+"},
            "other":{"type":"STRING","value":"__pattern::digit"},
            "_WHITESPACE":{"type":"STRING","value":"_WHITESPACE"}
        },
        "extras":[{"type":"PATTERN","value":"\\s+"}]
    });
    let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
        .convert()
        .unwrap();
    let token = |name| {
        grammar
            .wrapper_token_for(grammar.find_symbol_by_name(name).unwrap())
            .unwrap()
    };
    assert_eq!(
        grammar.tokens[&token("digit")].pattern,
        TokenPattern::Regex("[0-9]+".into())
    );
    assert_eq!(
        grammar.tokens[&token("other")].pattern,
        TokenPattern::String("__pattern::digit".into())
    );
    assert_eq!(
        grammar.tokens[&token("_WHITESPACE")].pattern,
        TokenPattern::String("_WHITESPACE".into())
    );
    assert_eq!(grammar.extras.len(), 1);
    assert_eq!(
        grammar.tokens[&grammar.extras[0]].pattern,
        TokenPattern::Regex(r"\s+".into())
    );
}

#[test]
fn test_literal_name_cannot_satisfy_missing_analysis_start() {
    let value = json!({"name":"stale","start_symbol":"ghost",
        "rules":{"root":{"type":"STRING","value":"ghost"}}});
    let err = GrammarJsConverter::new(from_json(&value).unwrap())
        .convert()
        .unwrap_err();
    assert!(err.to_string().contains("start_symbol 'ghost'"), "{err:#}");
}

#[test]
fn test_external_declarations_stay_distinct_from_same_spelling_literals() {
    let mut source = json!({"name":"external","externals":[{"type":"SYMBOL","name":"scanner"}],
        "rules":{"root":{"type":"STRING","value":"scanner"}}});
    let grammar = GrammarJsConverter::new(from_json(&source).unwrap())
        .convert()
        .unwrap();
    let terminal = grammar
        .wrapper_token_for(grammar.explicit_start_symbol().unwrap())
        .unwrap();
    assert_eq!(grammar.externals.len(), 1);
    assert_ne!(grammar.externals[0].symbol_id, terminal);
    assert!(!grammar.tokens.contains_key(&grammar.externals[0].symbol_id));
    source["start_symbol"] = json!("scanner");
    let err = GrammarJsConverter::new(from_json(&source).unwrap())
        .convert()
        .unwrap_err();
    assert!(
        err.to_string().contains("start_symbol 'scanner'"),
        "{err:#}"
    );

    source["start_symbol"] = json!("root");
    let mut invalid_wrapper = source.clone();
    invalid_wrapper["wrapper_token_relations"] = json!({"scanner":"scanner"});
    let err = GrammarJsConverter::new(from_json(&invalid_wrapper).unwrap())
        .convert()
        .unwrap_err();
    assert!(err.to_string().contains("wrapper 'scanner'"), "{err:#}");
    for names in [
        json!([{"name":"scanner"},{"name":"scanner"}]),
        json!([{"name":"root"}]),
    ] {
        source["externals"] = names;
        let err = GrammarJsConverter::new(from_json(&source).unwrap())
            .convert()
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("conflicts with an existing declaration"),
            "{err:#}"
        );
    }
}

#[test]
fn test_json_scanner_ordinals_include_literal_and_pattern_rows() {
    let source = json!({"name":"external", "externals":[
        {"type":"SYMBOL","name":"begin"},
        {"type":"STRING","value":"::"},
        {"type":"STRING","value":"\n"},
        {"type":"PATTERN","value":"[a-z]+"},
        {"name":"end"}
    ], "rules":{"root":{"type":"SEQ","members":[
        {"type":"SYMBOL","name":"begin"},
        {"type":"STRING","value":"::"},
        {"type":"SYMBOL","name":"end"}
    ]}}});
    let parsed = from_json(&source).expect("all scanner rows are present");
    let names = ["begin", "::", "\n", "[a-z]+", "end"];
    assert_eq!(parsed.externals.len(), names.len());
    for (index, external) in parsed.externals.iter().enumerate() {
        assert_eq!(external.name, names[index]);
        assert_eq!(external.symbol, format!("external_{index}"));
    }
    let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
    assert_eq!(grammar.externals.len(), names.len());
    let mut seen = std::collections::BTreeSet::new();
    for (external, name) in grammar.externals.iter().zip(names) {
        assert_eq!(external.name, name);
        assert!(seen.insert(external.symbol_id));
        assert!(!grammar.tokens.contains_key(&external.symbol_id));
        assert!(!grammar.rules.contains_key(&external.symbol_id));
    }
    let rule = &grammar.rules[&grammar.explicit_start_symbol().unwrap()][0];
    assert!(
        matches!(&rule.rhs[..],
            [Symbol::External(first), Symbol::Terminal(middle), Symbol::External(last)]
            if *first == grammar.externals[0].symbol_id && !seen.contains(middle)
                && *last == grammar.externals[4].symbol_id
        ),
        "{:?}",
        rule.rhs
    );
}

#[test]
fn test_malformed_external_declarations_cannot_disappear_or_change_ordinal() {
    let mut source = json!({"name":"external","rules":{"root":{"type":"STRING","value":"x"}}});
    for bad in [
        json!("scanner"),
        json!(null),
        json!({}),
        json!({"name":""}),
        json!({"name":7}),
        json!({"type":"SYMBOL","value":"x"}),
        json!({"type":"STRING","value":""}),
        json!({"type":"STRING","value":false}),
        json!({"type":"PATTERN","value":null}),
        json!({"type":"UNKNOWN","value":"scanner"}),
        json!({"type":17,"name":"scanner"}),
        json!({"type":"STRING","name":"scanner","value":"x"}),
        json!({"type":"PATTERN","name":"scanner","value":"a+"}),
    ] {
        source["externals"] = json!([{"name":"first"}, bad, {"name":"third"}]);
        let error = from_json(&source).unwrap_err().to_string();
        assert!(
            error.contains("externals[1]") && error.contains("name"),
            "{error}"
        );
    }
    source["externals"] = json!({"name":"outside"});
    let error = from_json(&source).unwrap_err().to_string();
    assert!(
        error.contains("externals") && error.contains("array"),
        "{error}"
    );
}

#[test]
fn test_nested_alternatives_keep_each_token_and_lexical_metadata() {
    let mut value = json!({"name":"choice","rules":{"root":{"type":"SEQ","members":[
        {"type":"CHOICE","members":[
            {"type":"IMMEDIATE_TOKEN","content":{"type":"STRING","value":"a"}},
            {"type":"TOKEN","content":{"type":"STRING","value":"b"}},
            {"type":"PATTERN","value":"[0-9]+"}
        ]},
        {"type":"STRING","value":"!"}
    ]}}});
    let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
        .convert()
        .unwrap();
    let root = grammar.explicit_start_symbol().unwrap();
    let Symbol::NonTerminal(choice) = grammar.rules[&root][0].rhs[0] else {
        panic!("expected choice helper")
    };
    let alternatives = &grammar.rules[&choice];
    let tokens: Vec<_> = alternatives
        .iter()
        .map(|rule| {
            let [Symbol::Terminal(id)] = rule.rhs.as_slice() else {
                panic!("expected single terminal")
            };
            (
                grammar.tokens[id].pattern.clone(),
                grammar.lexical_metadata_for(*id),
            )
        })
        .collect();
    assert_eq!(tokens.len(), 3);
    assert_eq!(tokens[0].0, TokenPattern::String("a".into()));
    assert_eq!(tokens[1].0, TokenPattern::String("b".into()));
    assert_eq!(tokens[2].0, TokenPattern::Regex("[0-9]+".into()));
    assert!(tokens[0].1.immediate && !tokens[1].1.immediate);
    assert_eq!(tokens[0].1.lexical_priority, TEXT_PRIORITY);
    assert_eq!(
        tokens[1].1.lexical_priority,
        TEXT_PRIORITY + adze_ir::TOKEN_WRAPPER_PRIORITY
    );
    assert_eq!(tokens[2].1, adze_ir::LexicalMetadata::default());

    value["rules"]["root"]["members"][0]["members"][2]["value"] = json!("(");
    let error = GrammarJsConverter::new(from_json(&value).unwrap())
        .convert()
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("invalid lexical pattern"),
        "{error:#}"
    );
}

#[test]
fn test_lexical_flags_distinguish_identical_literals_inside_sequences() {
    let value = json!({"name":"identical","rules":{"root":{"type":"SEQ","members":[
        {"type":"IMMEDIATE_TOKEN","content":{"type":"STRING","value":"a"}},
        {"type":"TOKEN","content":{"type":"STRING","value":"a"}},
        {"type":"STRING","value":"a"},
        {"type":"IMMEDIATE_TOKEN","content":{"type":"STRING","value":"a"}}
    ]}}});
    let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
        .convert()
        .unwrap();
    let root = grammar.explicit_start_symbol().unwrap();
    let ids: Vec<_> = grammar.rules[&root][0]
        .rhs
        .iter()
        .map(|atom| match atom {
            Symbol::Terminal(id) => *id,
            _ => panic!("expected terminal"),
        })
        .collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(ids[0], ids[3]);
    assert!(grammar.lexical_metadata_for(ids[0]).immediate);
    assert_eq!(
        grammar.lexical_metadata_for(ids[1]).lexical_priority,
        TEXT_PRIORITY + adze_ir::TOKEN_WRAPPER_PRIORITY
    );
    assert_eq!(
        grammar.lexical_metadata_for(ids[2]),
        adze_ir::LexicalMetadata {
            lexical_priority: TEXT_PRIORITY,
            ..Default::default()
        }
    );
}

#[test]
fn test_composite_rules_stay_nonterminals_regardless_of_order() {
    for kind in ["OPTIONAL", "REPEAT1"] {
        let source = json!({"type":"SEQ","members":[{"type":"SYMBOL","name":"list"},{"type":"STRING","value":"!"}]});
        let list = json!({"type":kind,"content":{"type":"STRING","value":"a"}});
        for rules in [
            json!({"source":source,"list":list}),
            json!({"list":list,"source":source}),
        ] {
            let value = json!({"name":"composite","start_symbol":"source","rules":rules});
            let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
                .convert()
                .unwrap();
            let start = grammar.explicit_start_symbol().unwrap();
            let list = grammar.find_symbol_by_name("list").unwrap();
            assert_eq!(
                grammar.rules[&start][0].rhs[0],
                Symbol::NonTerminal(list),
                "{kind}"
            );
            assert_eq!(grammar.rules[&list].len(), 2);
        }
    }
}

#[test]
fn test_contradictory_and_ambiguous_wrapper_relations_are_refused() {
    let mut value = json!({"name":"wrong","rules":{
        "root":{"type":"STRING","value":"a"},"other":{"type":"STRING","value":"b"},
        "indirect":{"type":"SYMBOL","name":"digit"},
        "digit":{"type":"PATTERN","value":"[0-9]+"},
        "again":{"type":"PATTERN","value":"[0-9]+"}
    }});
    for (wrapper, key) in [("root", "b"), ("indirect", "_/[0-9]+/")] {
        value["wrapper_token_relations"] = json!({(wrapper):key});
        let error = GrammarJsConverter::new(from_json(&value).unwrap())
            .convert()
            .unwrap_err();
        assert!(
            error.to_string().contains(wrapper) && error.to_string().contains(key),
            "{error:#}"
        );
    }
}

#[test]
fn test_malformed_identities_cannot_be_replaced_by_inference() {
    let base = json!({"name":"broken", "rules":{"root":{"type":"STRING","value":"a"}}});
    for (key, field) in [
        ("start_symbol", json!(42)),
        ("start_symbol", json!("")),
        ("wrapper_token_relations", json!({"root":42})),
        ("wrapper_token_relations", json!(42)),
        ("wrapper_token_relations", json!([null])),
        (
            "wrapper_token_relations",
            json!([{"wrapper":"root","token":"a"},{"wrapper":"root","token":"a"}]),
        ),
    ] {
        let mut value = base.clone();
        value[key] = field;
        assert!(from_json(&value).unwrap_err().to_string().contains(key));
    }
}

#[test]
fn test_unit_wrapper_must_own_the_actual_lowered_token() {
    let mut value = json!({"name":"unit", "word":"root", "rules":{
        "root":{"type":"SEQ","members":[{"type":"SYMBOL","name":"a"}]},
        "a":{"type":"STRING","value":"a"},"b":{"type":"STRING","value":"b"}
    }, "wrapper_token_relations":{"root":"a"}});
    let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
        .convert()
        .unwrap();
    let root = grammar.explicit_start_symbol().unwrap();
    let token = grammar.wrapper_token_for(root).unwrap();
    assert_eq!(grammar.rules[&root][0].rhs, [Symbol::Terminal(token)]);
    assert_eq!(
        grammar.tokens[&token].pattern,
        TokenPattern::String("a".into())
    );

    value["wrapper_token_relations"]["root"] = json!("b");
    let error = GrammarJsConverter::new(from_json(&value).unwrap())
        .convert()
        .unwrap_err();
    let message = error.to_string();
    assert!(
        message.contains("root") && message.contains("'b'"),
        "{error:#}"
    );
}

#[test]
fn test_declared_invalid_pattern_retains_typed_error() {
    let dir = tempfile::tempdir().unwrap();
    let options = adze_tool::pure_rust_builder::BuildOptions {
        out_dir: dir.path().display().to_string(),
        emit_artifacts: true,
        compress_tables: true,
    };
    let value = json!({"name":"badleaf","rules":{"root":{"type":"PATTERN","value":"("}}});
    let error = adze_tool::pure_rust_builder::build_parser_from_json(value.to_string(), options)
        .unwrap_err();
    let reason = error
        .downcast_ref::<adze_ir::LexicalPatternError>()
        .unwrap_or_else(|| panic!("{error:#}"));
    assert_eq!(reason.pattern, "(");
    assert!(
        !reason.owner.is_empty() && reason.message.contains("unclosed group"),
        "{reason}"
    );
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[test]
fn test_grammar_js_only_live_top_level_externals_set_ordinals() {
    for decoy in [
        "/* externals: $ => [42] */",
        "// externals: $ => [$.second,$.first]\n",
        "description: 'externals: $ => [42]',",
        "wrapper: {externals: $ => [42]},",
        "extra: $ => /externals: $ => [42]/,",
    ] {
        for live in ["", "externals: $ => [$.first, $.second],"] {
            let source = format!(
                "module.exports = grammar({{name:'x', {decoy} {live} rules:{{root:$ => 'a'}}}});"
            );
            for result in [
                GrammarJsParserV3::new(source.clone()).parse(),
                adze_tool::grammar_js::parse_grammar_js_v2(&source),
            ] {
                let parsed = result.unwrap_or_else(|e| panic!("{source}: {e:#}"));
                let names: Vec<_> = parsed
                    .externals
                    .iter()
                    .map(|item| item.name.as_str())
                    .collect();
                let expected: &[&str] = if live.is_empty() {
                    &[]
                } else {
                    &["first", "second"]
                };
                assert_eq!(names, expected, "{source}");
            }
        }
    }
}

#[test]
fn test_grammar_js_external_text_inside_rules_is_data() {
    let source =
        r#"module.exports = grammar({name:'x', rules:{root:$ => 'externals: $ => [42]'}});"#;
    let parsed = GrammarJsParserV3::new(source.into()).parse().unwrap();
    assert!(parsed.externals.is_empty());
    assert_eq!(parsed.rules.len(), 1);
    assert!(
        matches!(&parsed.rules["root"], adze_tool::grammar_js::Rule::String {value} if value == "externals: $ => [42]")
    );
}

#[test]
fn test_only_live_grammar_export_owns_the_rule_and_external() {
    let actual = r#"module.exports = grammar({name:'live', externals:$ => [$.outside, token('more'), "last",], rules:{root:$ => 'a'}});"#;
    let decoy =
        "module.exports = grammar({name:'dead', externals:$ => [$.wrong], rules:{root:$ => 'b'}});";
    for prefix in [
        format!("// {decoy}\n"),
        format!("/* {decoy} */"),
        format!("const other = \"{decoy}\";"),
    ] {
        let source = format!("{prefix}{actual}");
        for result in [
            GrammarJsParserV3::new(source.clone()).parse(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source),
        ] {
            let parsed = result.unwrap_or_else(|e| panic!("{source}: {e:#}"));
            assert_eq!(parsed.name, "live");
            assert_eq!(
                parsed
                    .externals
                    .iter()
                    .map(|t| t.name.as_str())
                    .collect::<Vec<_>>(),
                ["outside", "more", "last"]
            );
            assert!(
                matches!(&parsed.rules["root"],adze_tool::grammar_js::Rule::String{value} if value=="a")
            );
        }
    }
}

#[test]
fn test_conflicting_declarations_do_not_disappear_on_retry() {
    for members in [
        "rules:{ root:$ => 'a', root:$ => 'b' }",
        "rules:{ root:$ => 'a' }, rules:{ root:$ => 'b' }",
        "externals:$=>[$.a], externals:$=>[$.b], rules:{ root:$ => 'c' }",
    ] {
        let source = format!("module.exports = grammar({{name:'duplicate', {members}}});");
        for result in [
            GrammarJsParserV3::new(source.clone()).parse(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source),
        ] {
            let error = result.unwrap_err();
            assert!(
                error.to_string().contains("duplicate"),
                "{source}: {error:#}"
            );
        }
    }
}

#[test]
fn test_same_literal_references_are_independent_of_declaration_order() {
    let leaf = json!({"type":"STRING","value":"a"});
    let named = json!({"type":"SYMBOL","name":"named"});
    for body in [
        json!({"type":"SEQ","members":[leaf]}),
        json!({"type":"CHOICE","members":[leaf,named]}),
    ] {
        for rules in [
            json!({"root":body,"named":leaf}),
            json!({"named":leaf,"root":body}),
        ] {
            let mut value = json!({"name":"overlap", "start_symbol":"root","rules":rules});
            for relations in [json!({}), json!({"root":"a"})] {
                value["wrapper_token_relations"] = relations.clone();
                let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
                    .convert()
                    .unwrap();
                let root = grammar.explicit_start_symbol().unwrap();
                let token = grammar
                    .wrapper_token_for(grammar.find_symbol_by_name("named").unwrap())
                    .unwrap();
                assert_eq!(grammar.tokens.len(), 1);
                assert_eq!(grammar.rules[&root].len(), 1);
                assert_eq!(grammar.rules[&root][0].rhs, [Symbol::Terminal(token)]);
                if relations.get("root").is_some() {
                    assert_eq!(grammar.wrapper_token_for(root), Some(token));
                }
            }
            value["wrapper_token_relations"] = json!({"root":"\"a\""});
            assert!(
                GrammarJsConverter::new(from_json(&value).unwrap())
                    .convert()
                    .is_err()
            );
        }
    }
}

#[test]
fn test_live_grammar_after_division_and_regex_constants() {
    assert_live_exports(&[
        "const half = 10 / 2;",
        "const ratio = (total + 1) / count;",
        "if (ready) /[)]/.test(text);",
        "if /* c */ ((ready && f() / 2)) /* next */ /[(]/.test(text);",
        "if (obj.if() / 2) // next\n /[}]/.test(text);",
        "while (read((count + 1) / 2)) /[)]/.test(text);",
        "for (let i = 0; i < f() / 2; i++) /[}]/.test(text);",
        "function helper() { if (ready) return /[)]/.test(text); }",
        "const half = f() / 2;",
        "const half = obj.if() / 2;",
        "const half = obj. /* method */ if /* call */ () / 2;",
        "const half = obj?.while() / 2;",
        "const half = iffy(ready) / 2;",
        "const half = $if() / 2;",
        "const factor = size /* retained */ / 2;",
        "const re = /module.exports = grammar\\(ignored\\)/;",
        "function closes(s) { return /[)]/.test(s); }",
        "function opens(s) { return /* next */ /[(]/.test(s); }",
        "function helper() { throw /[}]/; }",
        "function f(s) { switch (s) { case /[)]/: return 1; } }",
        "const x = typeof /[)]/;",
        "const x = obj. /* named like a keyword */ return / 2;",
        "const x = returning / 2;",
        "const x = $return / 2;",
        "const x = return文 / 2;",
        "const x = return\u{0301} / 2;",
    ]);
}

#[test]
fn test_live_grammar_after_contextual_for_of() {
    assert_live_exports(&[
        "for (const item of /[)]/.source) {}",
        "for (of of /* iterable */ /[)]/.source) {}",
        "for (const of of /[(]/.source) {}",
        "for (let {of} of /[}]/.source) {}",
        "async function f() { for await (const x of /[)]/.source) {} }",
        "for (const item of /module.exports = grammar\\(decoy\\)/.source) {}",
        "for (const item of of / 2) {}",
        "for (let of = 10; of / 2; of--) {}",
        "for (const item of obj.of / 2) {}",
        "for (const item of f(of / 2)) {}",
        "const half = of / 2;",
    ]);
}

#[test]
fn test_live_grammar_after_blocks_and_object_values() {
    assert_live_exports(&[
        "function helper() {} /[)]/.test(text);",
        "async function* helper() { yield /[}]/; } /[)]/.test(text);",
        "function helper(arg = f()) /* body */ { return {} / 2; } /[}]/.test(text);",
        "if (ready) { helper(); } /[(]/.test(text);",
        "if (ready) {} else {} /[)]/.test(text);",
        "{ const f = function() {}; } /[)]/.test(text);",
        "const obj = {} / 2;",
        "const half = { value: f() } / 2;",
        "const f = function named() {} / 2;",
        "const f = function() { return /[)]/; } / 2;",
        "const half = (function helper() {}) / 2;",
    ]);
}

#[test]
fn test_live_grammar_after_update_operators() {
    assert_live_exports(&[
        "let n = 4; const half = n++ / 2;",
        "let n = 4; const half = n-- / 2;",
        "let n = 4; const half = ++n / 2;",
        "const half = obj.value /* updated */ ++ / 2;",
        "const half = values[i]-- / 2;",
        "const x = n + /[)]/.source;",
        "const x = n - /[(]/.source;",
        "const x = n+++/[}]/.source;",
        "const x = n++ / /[(]/.source.length;",
    ]);
}

fn assert_live_exports(prefixes: &[&str]) {
    for prefix in prefixes {
        let source =
            format!("{prefix} module.exports = grammar({{name:'simple',rules:{{root:$=>'a'}}}});");
        for result in [
            GrammarJsParserV3::new(source.clone()).parse(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source),
        ] {
            let parsed = result.unwrap_or_else(|e| panic!("{source}: {e:#}"));
            assert_eq!(parsed.name, "simple");
        }
    }
}

#[test]
fn test_only_empty_external_literals_are_invalid() {
    let source = r#"module.exports = grammar({name:'quoted', externals:$=>['  ',token(' '),$.last],rules:{root:$=>$.last}});"#;
    for parsed in [
        GrammarJsParserV3::new(source.into()).parse().unwrap(),
        adze_tool::grammar_js::parse_grammar_js_v2(source).unwrap(),
    ] {
        let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
        assert_eq!(
            grammar
                .externals
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["  ", " ", "last"]
        );
        let root = grammar.find_symbol_by_name("root").unwrap();
        assert_eq!(
            grammar.rules[&root][0].rhs,
            [Symbol::External(grammar.externals[2].symbol_id)]
        );
    }
    for invalid in ["''", "token('')"] {
        let text = source.replace("token(' ')", invalid);
        for result in [
            GrammarJsParserV3::new(text.clone()).parse(),
            adze_tool::grammar_js::parse_grammar_js_v2(&text),
        ] {
            assert!(format!("{:#}", result.unwrap_err()).contains("externals[1]"));
        }
    }
}

#[test]
fn test_repeated_lexical_leaf_retains_one_token_and_flags() {
    for (function, immediate, priority) in [
        ("token.immediate", true, 0),
        ("token", false, adze_ir::TOKEN_WRAPPER_PRIORITY),
    ] {
        for literal in ["x", "]", "-", "^"] {
            let leaf = format!("{function}(repeat1('{literal}'))");
            for rule in [
                leaf.clone(),
                format!("seq({leaf},'!')"),
                format!("choice({leaf},'!')"),
            ] {
                let source = format!(
                    "module.exports = grammar({{name:'marked',rules:{{root:$=>{rule}}}}});"
                );
                for parsed in [
                    GrammarJsParserV3::new(source.clone()).parse().unwrap(),
                    adze_tool::grammar_js::parse_grammar_js_v2(&source).unwrap(),
                ] {
                    let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
                    let root = grammar.find_symbol_by_name("root").unwrap();
                    let Symbol::Terminal(id) = grammar.rules[&root][0].rhs[0] else {
                        panic!("missing lexical leaf for {rule}");
                    };
                    let metadata = grammar.lexical_metadata_for(id);
                    assert_eq!(metadata.immediate, immediate);
                    assert_eq!(metadata.lexical_priority, priority);
                    let TokenPattern::Regex(pattern) = &grammar.tokens[&id].pattern else {
                        panic!("expected one run for {rule}");
                    };
                    let re = regex::Regex::new(&format!("^{pattern}$")).unwrap();
                    assert!(re.is_match(&literal.repeat(3)));
                    assert!(!re.is_match("") && !re.is_match("!"));
                }
            }
        }
    }
}

#[test]
fn test_compound_token_retains_priority_and_adjacency_in_both_parsers() {
    for (wrapper, immediate, priority) in [
        ("token.immediate", true, 0),
        ("token", false, adze_ir::TOKEN_WRAPPER_PRIORITY),
    ] {
        for (body, valid, invalid) in [
            ("seq(/[0-9]+/,'.',/[0-9]+/)", "12.34", "1x3"),
            ("choice('t','true','false','a.b')", "true", "aab"),
            ("seq('ab',/[a-z]+/)", "abxy", "ab xy"),
        ] {
            let source = format!(
                "module.exports = grammar({{name:'compound',rules:{{root:$=>choice({wrapper}({body}),'!')}}}});"
            );
            for parsed in [
                GrammarJsParserV3::new(source.clone()).parse().unwrap(),
                adze_tool::grammar_js::parse_grammar_js_v2(&source).unwrap(),
            ] {
                let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
                let root = grammar.find_symbol_by_name("root").unwrap();
                let [Symbol::Terminal(id)] = grammar.rules[&root][0].rhs.as_slice() else {
                    panic!("expected one lexical leaf for {body}");
                };
                let metadata = grammar.lexical_metadata_for(*id);
                assert_eq!(metadata.immediate, immediate);
                assert_eq!(metadata.lexical_priority, priority);
                let TokenPattern::Regex(pattern) = &grammar.tokens[id].pattern else {
                    panic!("expected a single compound token in {body}");
                };
                let re = regex::Regex::new(&format!("^(?:{pattern})$")).unwrap();
                assert!(re.is_match(valid), "{pattern}");
                assert!(!re.is_match(invalid), "{pattern}");
            }
        }
    }
}

#[test]
fn test_only_complete_word_declarations_on_the_export_are_authoritative() {
    for (member, expected) in [
        ("", None),
        ("word /* declaration */ : $ => $.$id,", Some("$id")),
        ("'word' : $ => $.id$,", Some("id$")),
    ] {
        let source = format!(
            r#"module.exports = grammar({{
                note:"name:'wrong', word: $ => $.decoy", name /* grammar */ : 'lexical', {member}
                rules:{{keyword:$=>$.id,word:$=>$.id,id:$=>/[a-z]+/,$id:$=>/[A-Z]+/,id$:$=>/[a-z]+/}}
            }});"#
        );
        for parsed in [
            GrammarJsParserV3::new(source.clone()).parse().unwrap(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source).unwrap(),
        ] {
            assert_eq!(parsed.name, "lexical");
            assert_eq!(parsed.word.as_deref(), expected);
            let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
            assert_eq!(
                grammar.word_token,
                expected.map(|name| grammar.find_symbol_by_name(name).unwrap()),
            );
        }
    }
    for member in ["word:$=>$.id()", "word:$=>$.id, word:$=>$.id", "word:42"] {
        let source =
            format!("module.exports = grammar({{name:'bad',{member},rules:{{id:$=>/[a-z]+/}}}});");
        for result in [
            GrammarJsParserV3::new(source.clone()).parse(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source),
        ] {
            let err = result.expect_err("unsupported word declaration");
            assert!(format!("{err:#}").contains("word"), "{err:#}");
        }
    }
}

#[test]
fn test_word_requires_an_actual_lexer_terminal() {
    for rule in ["$.letters", "choice('a','b')", "seq($.letters, $.letters)"] {
        let source = format!(
            "module.exports = grammar({{name:'bad',word:$=>$.id,rules:{{entry:$=>seq('if',$.id),id:$=>{rule},letters:$=>/[a-z]+/}}}});"
        );
        for parsed in [
            GrammarJsParserV3::new(source.clone()).parse().unwrap(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source).unwrap(),
        ] {
            let err = GrammarJsConverter::new(parsed).convert().unwrap_err();
            assert!(format!("{err:#}").contains("word rule 'id'"), "{err:#}");
        }
    }
}

#[test]
fn test_json_word_cannot_disappear_on_bad_input() {
    let mut value =
        json!({"name":"word", "word":null, "rules":{"id":{"type":"PATTERN","value":"[a-z]+"}}});
    assert_eq!(from_json(&value).unwrap().word, None);
    for word in [json!(1), json!([]), json!({}), json!("")] {
        value["word"] = word;
        assert!(from_json(&value).unwrap_err().to_string().contains("word"));
    }
}

#[test]
fn test_keyword_choice_keeps_literal_flags_and_field_position_with_a_word_rule() {
    for (wrapper, immediate, priority) in [
        ("token.immediate", true, 0),
        ("token", false, adze_ir::TOKEN_WRAPPER_PRIORITY),
    ] {
        let source = format!(
            "module.exports = grammar({{name:'keyword',word:$=>$.id,rules:{{root:$=>seq(field('kw',{wrapper}(choice('i','if','if'))),$.id),id:$=>/[a-z]+/}}}});"
        );
        for parsed in [
            GrammarJsParserV3::new(source.clone()).parse().unwrap(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source).unwrap(),
        ] {
            let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
            let root = grammar.explicit_start_symbol().unwrap();
            let entry = &grammar.rules[&root][0];
            let [Symbol::NonTerminal(keywords), Symbol::Terminal(_)] = entry.rhs.as_slice() else {
                panic!("expected a keyword choice followed by the identifier: {entry:?}");
            };
            assert_eq!(entry.fields.len(), 1);
            assert_eq!(entry.fields[0].1, 0);
            assert_eq!(grammar.fields[&entry.fields[0].0], "kw");
            let arms = &grammar.rules[keywords];
            assert_eq!(arms.len(), 2);
            for (arm, literal) in arms.iter().zip(["i", "if"]) {
                let [Symbol::Terminal(token)] = arm.rhs.as_slice() else {
                    panic!("expected one literal");
                };
                let metadata = grammar.lexical_metadata_for(*token);
                assert_eq!(metadata.immediate, immediate);
                assert_eq!(metadata.lexical_priority, TEXT_PRIORITY + priority);
                assert_eq!(
                    grammar.tokens[token].pattern,
                    TokenPattern::String(literal.to_owned())
                );
            }
        }
    }
}

#[test]
fn test_wrapped_literal_sequence_keeps_utf8_and_regex_characters_literal() {
    let value = json!({
        "name":"literal_run",
        "rules":{"root":{"type":"TOKEN","content":{"type":"SEQ","members":[
            {"type":"STRING","value":"a."},
            {"type":"STRING","value":"λ+"}
        ]}}}
    });
    let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
        .convert()
        .unwrap();
    let root = grammar.explicit_start_symbol().unwrap();
    let [Symbol::Terminal(token)] = grammar.rules[&root][0].rhs.as_slice() else {
        panic!("the sequence must have one terminal")
    };
    assert_eq!(
        grammar.tokens[token].pattern,
        TokenPattern::String("a.λ+".into())
    );
    assert_eq!(
        grammar.lexical_metadata_for(*token).lexical_priority,
        TEXT_PRIORITY + adze_ir::TOKEN_WRAPPER_PRIORITY
    );
}

#[test]
fn test_wrapped_pattern_sequence_stays_one_token() {
    for (sequence, expected) in [
        ("/[a-z]+/, /[a-z]+/", "(?:[a-z]+)(?:[a-z]+)"),
        ("/a|b/, /x|y/", "(?:a|b)(?:x|y)"),
    ] {
        let source = format!(
            "module.exports = grammar({{name:'pair',rules:{{root:$=>choice(token.immediate(seq({sequence})),'!')}}}});"
        );
        for parsed in [
            GrammarJsParserV3::new(source.clone()).parse().unwrap(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source).unwrap(),
        ] {
            let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
            let root = grammar.explicit_start_symbol().unwrap();
            let patterns = grammar.rules[&root]
                .iter()
                .map(|rule| match rule.rhs.as_slice() {
                    [Symbol::Terminal(token)] => grammar.tokens[token].pattern.clone(),
                    other => panic!("each alternative must be one token, got {other:?}"),
                })
                .collect::<Vec<_>>();
            assert_eq!(
                patterns,
                [
                    TokenPattern::Regex(expected.into()),
                    TokenPattern::String("!".into()),
                ]
            );
        }
    }
}

#[test]
fn test_unrepresentable_lexical_wrappers_are_not_syntax() {
    for rule in [
        "token.immediate(repeat('x'))",
        "choice(token.immediate(seq(/[a-z]+/, /[a-z]+$/)),'!')",
        "token(choice('x', optional('y')))",
        "token(seq(/a|b/,/x|y$/))",
    ] {
        let source = format!("module.exports = grammar({{name:'bad',rules:{{root:$=>{rule}}}}});");
        for parsed in [
            GrammarJsParserV3::new(source.clone()).parse().unwrap(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source).unwrap(),
        ] {
            let error = GrammarJsConverter::new(parsed).convert().unwrap_err();
            assert!(
                format!("{error:#}").contains("unsupported lexical wrapper"),
                "{rule}: {error:#}"
            );
        }
    }
}

#[test]
fn test_compound_wrappers_become_one_token() {
    for (rule, length) in [
        ("seq(token(repeat1('ab')),'!')", 2),
        ("token(seq('x',choice('a','b')))", 1),
        ("token(prec(3,'x'))", 1),
    ] {
        let source = format!("module.exports = grammar({{name:'good',rules:{{root:$=>{rule}}}}});");
        for parsed in [
            GrammarJsParserV3::new(source.clone()).parse().unwrap(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source).unwrap(),
        ] {
            let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
            assert_eq!(grammar.tokens.len(), length, "{rule}");
        }
    }
}

#[test]
fn test_both_grammar_js_paths_preserve_the_declared_start_above_a_nested_choice() {
    let source =
        r#"module.exports = grammar({name:'nested', rules:{root:$=>seq(choice('a','b'),'!')}});"#;
    for parsed in [
        adze_tool::grammar_js::parse_grammar_js_v2(source).unwrap(),
        GrammarJsParserV3::new(source.into()).parse().unwrap(),
    ] {
        assert_eq!(parsed.start_symbol.as_deref(), Some("root"));
        let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
        assert_eq!(
            grammar.explicit_start_symbol(),
            grammar.find_symbol_by_name("root")
        );
    }
}

#[test]
fn test_both_grammar_js_paths_preserve_immediate_lexical_flags() {
    let source = r#"module.exports = grammar({name:'marked', rules:{root:$=>seq(token.immediate('a'),token('b'))}});"#;
    for parsed in [
        GrammarJsParserV3::new(source.into()).parse().unwrap(),
        adze_tool::grammar_js::parse_grammar_js_v2(source).unwrap(),
    ] {
        let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
        let root = grammar.find_symbol_by_name("root").unwrap();
        let [Symbol::Terminal(a), Symbol::Terminal(b)] = grammar.rules[&root][0].rhs.as_slice()
        else {
            panic!("expected two terminals")
        };
        assert!(grammar.lexical_metadata_for(*a).immediate);
        assert_eq!(
            grammar.lexical_metadata_for(*b).lexical_priority,
            TEXT_PRIORITY + adze_ir::TOKEN_WRAPPER_PRIORITY
        );
    }
}

#[test]
fn test_unsupported_js_does_not_lower_to_an_empty_rule() {
    for body in [
        "unknown('a')",
        "missing",
        "seq('a',unknown('b'))",
        "token.immediate()",
        "choice(...unknown)",
    ] {
        let source =
            format!("module.exports = grammar({{name:'broken',rules:{{root:$=>{body}}}}});");
        for result in [
            GrammarJsParserV3::new(source.clone()).parse(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source),
        ] {
            let error = result.unwrap_err();
            assert!(format!("{error:#}").contains("root"), "{error:#}");
        }
    }
}

#[test]
fn test_grammar_js_leaf_declarations_cannot_hide_trailing_syntax() {
    for body in [
        "'a' + unknown",
        "/abc/i",
        "$.a.invalid",
        "token.immediate('a') + 'b'",
        "seq('a', 'b' + 'c')",
    ] {
        let source = format!(
            "module.exports = grammar({{name:'suffix',rules:{{root:$=>{body}, a:$=>'a'}}}});"
        );
        for result in [
            GrammarJsParserV3::new(source.clone()).parse(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source),
        ] {
            let error = result.unwrap_err();
            assert!(format!("{error:#}").contains("root"), "{error:#}");
        }
    }
}

#[test]
fn test_external_reference_uses_the_declared_identifier_spelling() {
    for name in ["scan$", "$event", "π", "cafe\u{301}"] {
        let source = format!(
            "module.exports = grammar({{name:'ref',externals:$=>[$.{name}],rules:{{root:$=>$.{name}}}}});"
        );
        for result in [
            GrammarJsParserV3::new(source.clone()).parse(),
            adze_tool::grammar_js::parse_grammar_js_v2(&source),
        ] {
            let parsed = result.unwrap_or_else(|e| panic!("{name}: {e:#}"));
            assert_eq!(parsed.externals.len(), 1);
            assert_eq!(parsed.externals[0].name, name);
            assert!(
                matches!(&parsed.rules["root"], adze_tool::grammar_js::Rule::Symbol {name: reference} if reference == name)
            );
            let grammar = GrammarJsConverter::new(parsed).convert().unwrap();
            assert_eq!(grammar.externals[0].name, name);
            let rule = &grammar.rules[&grammar.explicit_start_symbol().unwrap()][0];
            assert_eq!(rule.rhs, [Symbol::External(grammar.externals[0].symbol_id)]);
        }
    }
}

#[test]
fn test_file_builder_declines_dropped_external_rows_before_writing() {
    use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_js};
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("grammar.js");
    let out = dir.path().join("generated");
    fs::create_dir(&out).unwrap();
    let options = BuildOptions {
        out_dir: out.display().to_string(),
        emit_artifacts: true,
        compress_tables: true,
    };
    let source = r#"module.exports = grammar({name:'live', externals:$ => [$.first, $.second, $.third], rules:{root:$ => 'a'}});"#;
    fs::write(&file, source).unwrap();
    let built = build_parser_from_grammar_js(&file, options.clone()).unwrap();
    let old = fs::read(&built.parser_path).unwrap();
    assert!(!old.is_empty());
    for missing in [
        "42",
        "",
        "/* empty */",
        "$.not.a.name",
        "token(foo)",
        "$.bad + $.other",
    ] {
        fs::write(&file, source.replace("$.second", missing)).unwrap();
        let error = build_parser_from_grammar_js(&file, options.clone())
            .err()
            .unwrap_or_else(|| panic!("invalid external was admitted: {missing:?}"));
        assert!(format!("{error:#}").contains("externals[1]"), "{error:#}");
        assert_eq!(fs::read(&built.parser_path).unwrap(), old);
    }
}

#[test]
fn test_grammar_js_external_rows_cannot_disappear() {
    let source = r#"module.exports = grammar({
        name:"scanner",
        externals: $ => [$.first, 42, $.third],
        rules:{root: $ => "a"},
    });"#;
    assert!(
        GrammarJsParserV3::new(source.into())
            .parse()
            .unwrap_err()
            .to_string()
            .contains("externals[1]")
    );
    let named = source.replace("42", "// comma, ] in a comment\n $.second /* , ] */");
    let grammar = GrammarJsParserV3::new(named).parse().unwrap();
    assert_eq!(
        grammar
            .externals
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
    for row in ["", "/* empty */", "$.two + $.three", "$.second.extra"] {
        let error = GrammarJsParserV3::new(source.replace("42", row))
            .parse()
            .unwrap_err();
        assert!(error.to_string().contains("externals[1]"), "{error:#}");
    }
}
