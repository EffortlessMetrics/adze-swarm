use adze_tool::grammar_js::{GrammarJsConverter, from_json};
use serde_json::json;
fn main() {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo::rustc-cfg=adze_unsafe_attrs");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let file = out.join("grammar.js");
    let source = r#"
        function closes(s) { return /[)]/.test(s); }
        if /* header */ ((f() / 2) > 1) /[)]/.test(text);
        const ratio = obj.if() / 2;
        function helper() {} /[)]/.test(text);
        for (const item of /[)]/.source) {}
        let n = 4; const half = n++ / 2;
        const value = function() {} / 2;
        module.exports = grammar({name:'marked',rules:{
            entry: $ => seq('!', token.immediate(repeat1('x')))
        }});
    "#;
    std::fs::write(&file, source).unwrap();
    let options = adze_tool::BuildOptions {
        out_dir: out.to_str().unwrap().to_owned(),
        ..Default::default()
    };
    let marked =
        adze_tool::pure_rust_builder::build_parser_from_grammar_js(&file, options.clone()).unwrap();
    let old = std::fs::read(&marked.parser_path).unwrap();
    assert!(!old.is_empty());
    std::fs::write(&file, source.replace("repeat1", "repeat")).unwrap();
    let refusal = adze_tool::pure_rust_builder::build_parser_from_grammar_js(&file, options)
        .err()
        .expect("nullable token wrapper must fail");
    assert!(
        format!("{refusal:#}").contains("unsupported lexical wrapper"),
        "{refusal:#}"
    );
    assert_eq!(std::fs::read(&marked.parser_path).unwrap(), old);
    for (name, token) in [
        ("one_kw", "token(choice('if'))"),
        ("many_kw", "token(choice('i','if','for'))"),
        ("seq_kw", "token(seq('i','f'))"),
        ("regex_kw", "token(/if|for/)"),
        ("named_kw", "$.keyword"),
    ] {
        let extra = if token == "$.keyword" {
            ",keyword:$=>token(choice('if','for'))"
        } else {
            ""
        };
        let js = format!(
            r#"module.exports = grammar({{
            name:'{name}', word /* declaration */ : $ => $.id, extras:$=>[/\s+/],
            rules:{{entry:$=>seq({token}, $.id),id:$=>/[a-z]+/{extra}}}
        }});"#
        );
        std::fs::write(&file, js).unwrap();
        adze_tool::pure_rust_builder::build_parser_from_grammar_js(
            &file,
            adze_tool::BuildOptions {
                out_dir: out.to_str().unwrap().to_owned(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    for (kind, leaf, text) in [
        (
            "pattern",
            json!({"type":"PATTERN","value":"[a-z]+"}),
            "word",
        ),
        ("literal", json!({"type":"STRING","value":"q"}), "q"),
        ("same_name", json!({"type":"STRING","value":"leaf"}), "leaf"),
    ] {
        for choice in [false, true] {
            let name = format!(
                "imported_{kind}_{}",
                if choice { "choice" } else { "sequence" }
            );
            let reference = json!({"type":"SYMBOL","name":"leaf"});
            let entry = if choice {
                json!({"type":"CHOICE","members":[reference,{"type":"STRING","value":"!"}]})
            } else {
                json!({"type":"SEQ","members":[reference]})
            };
            let value = json!({"name":name,"start_symbol":"source_file","rules":{"source_file":entry,"leaf":leaf}});
            let grammar = GrammarJsConverter::new(from_json(&value).unwrap())
                .convert()
                .unwrap();
            let start = grammar.explicit_start_symbol().unwrap();
            let wrapper = grammar.find_symbol_by_name("leaf").unwrap();
            let binding = grammar.wrapper_token_for(wrapper).unwrap();
            assert_ne!(binding, wrapper);
            assert!(!grammar.tokens.contains_key(&wrapper));
            assert!(grammar.rules.contains_key(&wrapper));
            let result =
                adze_tool::build_parser(grammar, adze_tool::BuildOptions::default()).unwrap();
            let code = format!(
                "const GRAMMAR_NAME: &str = {name:?}; pub const BINDING: u16 = {}; pub const WRAPPER: u16 = {}; pub const START: u16 = {}; pub const SOURCE: &str = {text:?}; {}",
                binding.0, wrapper.0, start.0, result.parser_code
            );
            std::fs::write(
                std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join(format!("{name}.rs")),
                code,
            )
            .unwrap();
        }
    }
    let nested = json!({"type":"CHOICE","members":[
        {"type":"STRING","value":"a"}, {"type":"STRING","value":"b"}
    ]});
    let suffix = json!({"type":"STRING","value":"!"});
    let entry = json!({"type":"SEQ","members":[{"type":"SYMBOL","name":"maybe"},suffix]});
    let maybe = json!({"type":"OPTIONAL","content":{"type":"STRING","value":"a"}});
    let decimal = json!({"type":"TOKEN","content":{"type":"SEQ","members":[
        {"type":"PATTERN","value":"[0-9]+"}, {"type":"STRING","value":"."},
        {"type":"PATTERN","value":"[0-9]+"}
    ]}});
    let boolean = json!({"type":"TOKEN","content":{"type":"CHOICE","members":[
        {"type":"STRING","value":"t"}, {"type":"STRING","value":"true"},
        {"type":"STRING","value":"false"}, {"type":"STRING","value":"a.b"}
    ]}});
    let prefixed = json!({"type":"IMMEDIATE_TOKEN","content":{"type":"SEQ","members":[
        {"type":"STRING","value":"ab"}, {"type":"PATTERN","value":"[a-z]+"}
    ]}});
    for (name, rules) in [
        (
            "nested",
            json!({"entry":{"type":"SEQ","members":[nested,suffix]}}),
        ),
        ("forward", json!({"entry":entry,"maybe":maybe})),
        ("backward", json!({"maybe":maybe,"entry":entry})),
        ("decimal", json!({"entry":decimal})),
        ("boolean", json!({"entry":boolean})),
        ("prefixed", json!({"entry":prefixed})),
    ] {
        let grammar = json!({"name":name,"start_symbol":"entry","rules":rules});
        let result = adze_tool::pure_rust_builder::build_parser_from_json(
            grammar.to_string(),
            adze_tool::BuildOptions::default(),
        )
        .unwrap();
        std::fs::write(
            std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join(format!("{name}.rs")),
            format!(
                "const GRAMMAR_NAME: &str = {name:?}; {}",
                result.parser_code
            ),
        )
        .unwrap();
    }
    use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};
    let mut sparse = Grammar::new("sparse_entry".into());
    for (id, name, text) in [(99, "real_token", "x"), (150, "helper_token", "y")] {
        sparse.tokens.insert(
            SymbolId(id),
            Token {
                name: name.into(),
                pattern: TokenPattern::String(text.into()),
                fragile: false,
            },
        );
    }
    for (index, owner, token, name) in [(0, 2, 150, "earlier_helper"), (1, 17, 99, "renamed_entry")]
    {
        sparse.rule_names.insert(SymbolId(owner), name.into());
        sparse.add_rule(Rule {
            lhs: SymbolId(owner),
            rhs: vec![Symbol::Terminal(SymbolId(token))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(index),
        });
    }
    sparse.set_start_symbol(SymbolId(17));
    let result = adze_tool::build_parser(sparse, adze_tool::BuildOptions::default()).unwrap();
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("sparse.rs"),
        format!(
            "const GRAMMAR_NAME: &str = \"sparse_entry\"; {}",
            result.parser_code
        ),
    )
    .unwrap();
    let mut ambiguous = Grammar::new("sparse_ambiguous".into());
    for (id, name, text) in [(99, "x", "x"), (150, "y", "y")] {
        ambiguous.tokens.insert(
            SymbolId(id),
            Token {
                name: name.into(),
                pattern: TokenPattern::String(text.into()),
                fragile: false,
            },
        );
    }
    for (production, owner, token, name) in [
        (0, 2, 150, "earlier_helper"),
        (1, 17, 99, "renamed_entry"),
        (2, 17, 99, "renamed_entry"),
    ] {
        ambiguous.rule_names.insert(SymbolId(owner), name.into());
        ambiguous.add_rule(Rule {
            lhs: SymbolId(owner),
            rhs: vec![Symbol::Terminal(SymbolId(token))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(production),
        });
    }
    ambiguous.set_start_symbol(SymbolId(17));
    let result = adze_tool::build_parser(ambiguous, adze_tool::BuildOptions::default()).unwrap();
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("sparse_ambiguous.rs"),
        format!(
            "const GRAMMAR_NAME: &str = \"sparse_ambiguous\"; {}",
            result.parser_code
        ),
    )
    .unwrap();
    adze_tool::build_parser_for_crate(
        std::path::Path::new("src/lib.rs"),
        adze_tool::BuildOptions::default(),
    )
    .unwrap();
}
