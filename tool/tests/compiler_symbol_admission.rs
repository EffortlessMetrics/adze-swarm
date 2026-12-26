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
