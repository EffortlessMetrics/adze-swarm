//! A rejected input grammar must not replace a working generated parser.
use adze_glr_core::GLRError;
use adze_ir::{Grammar, Symbol, SymbolId, Token, TokenPattern, builder::GrammarBuilder};
use adze_tool::pure_rust_builder::{BuildOptions, build_parser};

fn working() -> Grammar {
    GrammarBuilder::new("compiler_partition")
        .token("number", "7")
        .rule("source_file", vec!["number"])
        .start("source_file")
        .try_build()
        .unwrap()
}

#[test]
fn named_empty_bucket_requires_no_native_goto() {
    let mut g = working();
    g.rules.entry(SymbolId(5)).or_default();
    g.rule_names.insert(SymbolId(5), "unused".into());
    let directory = tempfile::tempdir().unwrap();
    for compress_tables in [false, true] {
        let result = build_parser(
            g.clone(),
            BuildOptions {
                out_dir: directory.path().display().to_string(),
                emit_artifacts: false,
                compress_tables,
            },
        )
        .unwrap();
        assert!(
            !result.node_types_json.contains("\"unused\""),
            "{}",
            result.node_types_json
        );
    }
}

#[test]
fn shadowed_scanner_extra_preserves_its_rule_and_lexer_slot() {
    for early in [true, false] {
        let mut builder = GrammarBuilder::new("scanner_partition");
        if early {
            builder = builder.external("comment").extra("comment");
        }
        builder = builder
            .rule("root", vec!["comment"])
            .rule("comment", vec!["open", "close"])
            .token("open", "a")
            .token("close", "b");
        if !early {
            builder = builder.extra("comment").external("comment");
        }
        let grammar = builder.start("root").try_build().unwrap();
        let root = grammar.explicit_start_symbol().unwrap();
        let comment = grammar.find_symbol_by_name("comment").unwrap();
        let scanner = grammar.externals[0].symbol_id;
        assert_ne!(comment, scanner);
        assert_eq!(grammar.rules[&root][0].rhs, [Symbol::NonTerminal(comment)]);
        let directory = tempfile::tempdir().unwrap();
        for compress_tables in [false, true] {
            build_parser(
                grammar.clone(),
                BuildOptions {
                    out_dir: directory.path().display().to_string(),
                    emit_artifacts: false,
                    compress_tables,
                },
            )
            .unwrap();
        }
        assert_eq!(grammar.extras, [scanner]);
    }
}

#[test]
fn public_builder_rejects_colliding_inputs_before_writing_and_can_retry() {
    let directory = tempfile::tempdir().unwrap();
    for compress_tables in [false, true] {
        let options = || BuildOptions {
            out_dir: directory.path().display().to_string(),
            emit_artifacts: false,
            compress_tables,
        };
        let original = build_parser(working(), options()).unwrap();
        let saved = std::fs::read(&original.parser_path).unwrap();
        assert!(!saved.is_empty());

        for use_eof in [false, true] {
            let mut broken = working();
            let owner = broken.explicit_start_symbol().unwrap();
            let input = if use_eof { SymbolId(0) } else { owner };
            if !use_eof {
                broken.tokens.insert(
                    input,
                    Token {
                        name: "collision".into(),
                        pattern: TokenPattern::String("x".into()),
                        fragile: false,
                    },
                );
            }
            broken.rules.get_mut(&owner).unwrap()[0].rhs = vec![Symbol::Terminal(input)];
            let error = build_parser(broken, options()).expect_err("refuse invalid input ID");
            assert!(
                matches!(error.downcast_ref::<GLRError>(), Some(GLRError::InvalidSymbolState { operation })
                    if operation.contains("compiler_partition") && operation.contains(&format!("symbol {}", input.0))),
                "{error:#}"
            );
            assert_eq!(std::fs::read(&original.parser_path).unwrap(), saved);
        }
        let repaired = build_parser(working(), options()).unwrap();
        assert_eq!(repaired.parser_path, original.parser_path);
        assert_eq!(std::fs::read(&repaired.parser_path).unwrap(), saved);
    }
}
