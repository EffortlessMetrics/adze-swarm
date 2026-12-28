fn main() {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo::rerun-if-changed=src/lib.rs");
    let source = std::path::PathBuf::from("src/lib.rs");
    adze_tool::build_parsers(&source);
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());

    // These two sibling controls deliberately select a non-first alternative.
    // Preserve the source-extracted grammar and make the choice explicit. Equal
    // regexes share a token, so the priority of the second variant's rule
    // decides between the two siblings.
    for value in adze_tool::generate_grammars(&source).expect("extract actual annotated grammars") {
        let name = value["name"].as_str().expect("grammar name");
        if name == "shadowed_list" {
            let mut imported = value.clone();
            let entry = "Root_Words_value_vec_contents";
            let helper = "_adze_optional_Root_Words_value_vec_contents";
            imported["rules"][entry]
                .as_object_mut()
                .unwrap()
                .remove("adze_vector")
                .unwrap();
            let slot = &mut imported["rules"]["Root"]["members"][0]["content"];
            let original = slot.take();
            assert_eq!(original["members"][0]["type"], "BLANK");
            *slot = original["members"][1].clone();
            slot["name"] = helper.into();
            imported["rules"][helper] = original["members"][0].clone();
            adze_tool::pure_rust_builder::build_parser_from_json(
                imported.to_string(),
                Default::default(),
            )
            .expect("generate unannotated public JSON control");
            continue;
        }
        if !matches!(
            name,
            "shared_pattern_identity" | "same_regex_wrapped_siblings" | "same_named_leaves"
        ) {
            continue;
        }
        let grammar_js = adze_tool::grammar_js::from_json(&value)
            .expect("convert source metadata to grammar.js IR");
        let mut grammar = adze_tool::GrammarJsConverter::new(grammar_js)
            .convert()
            .expect("convert source grammar preserving wrapper identities");
        let selected = if name == "shared_pattern_identity" {
            grammar
                .tokens
                .iter()
                .find_map(|(id, token)| (token.name == r"/\d+/").then_some(*id))
        } else {
            let second = if name == "same_named_leaves" {
                "Choice_ASecond_value"
            } else {
                "Choice_ASecond"
            };
            let wrapper = grammar
                .find_symbol_by_name(second)
                .expect("declared second variant has its own rule");
            for rule in grammar.rules.get_mut(&wrapper).unwrap() {
                rule.precedence = Some(adze_ir::PrecedenceKind::Static(10));
            }
            let token = grammar.wrapper_token_for(wrapper);
            if name == "same_named_leaves" {
                let id = token.expect("declared second variant has a backing token");
                println!("cargo::rustc-env=SELECTED_NAMED_TOKEN={}", id.0);
            }
            token
        };
        // Missing inline identity is retained as a runtime assertion failure on
        // the old producer, not hidden by a fixture setup failure.
        if let Some(token) = selected {
            grammar.boost_token_lexical_priority(token, 10);
        }
        let ordinary = out.join(format!("grammar_{name}/parser_{name}.rs"));
        let ordinary_bytes = std::fs::read(&ordinary).expect("ordinary public-route parser");
        adze_tool::pure_rust_builder::build_parser(
            grammar,
            adze_tool::pure_rust_builder::BuildOptions {
                out_dir: out.join("controlled").to_str().unwrap().to_owned(),
                ..adze_tool::pure_rust_builder::BuildOptions::default()
            },
        )
        .expect("generate priority-controlled native sibling parser");
        assert_eq!(
            std::fs::read(&ordinary).unwrap(),
            ordinary_bytes,
            "controlled priority build must not overwrite ordinary parser output"
        );
    }
}
