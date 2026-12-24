//! Imported grammar JSON/grammar.js preserves explicit compiler identity (#862 PR3).

use adze_ir::{Symbol, TokenPattern};
use adze_tool::grammar_js::{GrammarJsConverter, GrammarJsParserV3, from_json};
use serde_json::json;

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
fn test_malformed_external_declarations_cannot_disappear_or_change_ordinal() {
    let mut source = json!({"name":"external","rules":{"root":{"type":"STRING","value":"x"}}});
    for bad in [
        json!("scanner"),
        json!(null),
        json!({}),
        json!({"name":""}),
        json!({"name":7}),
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
