use adze_tool::grammar_js::{GrammarJsConverter, from_json};
use serde_json::json;
mod inline_build;
#[cfg(feature = "selected-trees")]
mod reference;
fn main() {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo::rustc-cfg=adze_unsafe_attrs");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    #[cfg(feature = "selected-trees")]
    reference::compile(&out);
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
    inline_build::generate(&options);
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
    // The same prefix reaches two separate lookahead modes after a
    // reduce/reduce conflict. One expects "qq", the other expects "rr".
    let modes = adze_ir::builder::GrammarBuilder::new("fork_modes")
        .token("x", "x")
        .token("a", "a")
        .token("qq", "qq")
        .token("rr", "rr")
        .rule("source_file", vec!["left", "a", "qq"])
        .rule("source_file", vec!["right", "a", "rr"])
        .rule("left", vec!["x"])
        .rule("right", vec!["x"])
        .start("source_file")
        .build();
    adze_tool::build_parser(modes, adze_tool::BuildOptions::default()).unwrap();

    for (name, required, accepts_prefix, width) in [
        ("fork_gaps", "aa;", false, 1),
        ("fork_separator", ";", false, 1),
        ("fork_list", ";", true, 1),
        ("fork_wrapped", "mustWhitespace", true, 1),
        ("fork_line", ";", true, 1),
        ("fork_pair", ";", false, 2),
        ("fork_list_pair", ";", true, 2),
        ("fork_list_triple", ";", true, 3),
    ] {
        let tail = |branch, token| {
            let mut parts = vec![branch, required];
            if name == "fork_line" {
                parts.push("nl");
            }
            parts.extend(std::iter::repeat_n(token, width));
            parts.push("pad");
            parts
        };
        let gaps = adze_ir::builder::GrammarBuilder::new(name)
            .token("x", "x")
            .token(required, required)
            .token("qq", "qq")
            .token("rr", "rr")
            .token("t", "t");
        let gaps = if matches!(name, "fork_list" | "fork_wrapped") {
            gaps.token("notwhitespace", "notwhitespace")
                .token("ordinary_space", r"/\s/")
                .token("mustWhitespace", "mustWhitespace")
        } else {
            gaps
        };
        let gaps = if name == "fork_wrapped" {
            gaps.rule("trivia", vec!["t"]).extra("trivia")
        } else {
            gaps.extra("t")
        };
        let gaps = if name == "fork_line" {
            gaps.token("nl", "\n")
        } else {
            gaps
        };
        let gaps = gaps
            .rule("source_file", tail("left", "qq"))
            .rule("source_file", tail("right", "rr"))
            .rule("left", vec!["x"])
            .rule("right", vec!["x"])
            .rule("pad", vec![]);
        let gaps = if accepts_prefix {
            gaps.rule("source_file", vec!["left"])
        } else {
            gaps
        };
        let gaps = gaps.start("source_file").build();
        adze_tool::build_parser(gaps, adze_tool::BuildOptions::default()).unwrap();
    }

    let prefix = adze_ir::builder::GrammarBuilder::new("fork_prefix")
        .token("x", "x")
        .token("t", "t")
        .extra("t")
        .rule("source_file", vec!["left"])
        .rule("source_file", vec!["right", "pad"])
        .rule("left", vec!["x"])
        .rule("right", vec!["x"])
        .rule("pad", vec![])
        .start("source_file")
        .build();
    adze_tool::build_parser(prefix, adze_tool::BuildOptions::default()).unwrap();

    for (name, reverse) in [("branch_xy", false), ("branch_yx", true)] {
        build_branch(name, reverse);
    }
    adze_tool::build_parser_for_crate(
        std::path::Path::new("src/lib.rs"),
        adze_tool::BuildOptions::default(),
    )
    .unwrap();
}

// The terminal alternatives have the same owner and width. Only the
// actual reduction can choose their distinct field and display alias.
fn build_branch(name: &str, reverse: bool) {
    use adze_ir::{
        AliasSequence, FieldId, Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern,
    };
    let mut grammar = Grammar::new(name.into());
    for (id, kind, literal) in [
        (99, "letter_x", "x"),
        (150, "letter_y", "y"),
        (42, "plus", "+"),
    ] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: kind.into(),
                pattern: TokenPattern::String(literal.into()),
                fragile: false,
            },
        );
    }
    for (field, label) in [
        (2, "char_x"),
        (8, "char_y"),
        (10, "left"),
        (11, "right"),
        (12, "value"),
    ] {
        grammar.fields.insert(FieldId(field), label.into());
    }
    let file = SymbolId(48);
    let expr = SymbolId(17);
    grammar.rule_names.insert(file, "source_file".into());
    grammar.rule_names.insert(expr, "sum".into());
    grammar.set_start_symbol(file);
    grammar.add_rule(Rule {
        lhs: file,
        rhs: vec![Symbol::NonTerminal(expr)],
        precedence: None,
        associativity: None,
        fields: vec![(FieldId(12), 0)],
        production_id: ProductionId(4),
    });
    let mut atoms = [(99, 2, 13, "sum"), (150, 8, 6, "source_file")];
    if reverse {
        atoms.reverse();
    }
    for (id, field, pid, alias) in atoms {
        grammar.add_rule(Rule {
            lhs: expr,
            rhs: vec![Symbol::Terminal(SymbolId(id))],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(field), 0)],
            production_id: ProductionId(pid),
        });
        grammar.alias_sequences.insert(
            ProductionId(pid),
            AliasSequence {
                aliases: vec![Some(alias.into())],
            },
        );
    }
    grammar.max_alias_sequence_length = 1;
    grammar.add_rule(Rule {
        lhs: expr,
        rhs: vec![
            Symbol::NonTerminal(expr),
            Symbol::Terminal(SymbolId(42)),
            Symbol::NonTerminal(expr),
        ],
        precedence: None,
        associativity: None,
        fields: vec![(FieldId(10), 0), (FieldId(11), 2)],
        production_id: ProductionId(2),
    });
    grammar.refresh_production_ids().unwrap();
    grammar.validate().unwrap();
    adze_tool::build_parser(grammar, adze_tool::BuildOptions::default()).unwrap();
}
