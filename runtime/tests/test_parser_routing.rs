//! How `ParserBackend` and `parser_v4` treat a table with conflicts.
//!
//! `generated_engine_execution.rs` checks which engine generated code enters.

#[cfg(test)]
mod parser_routing_tests {
    /// Test: Conflicted table in parser_v4 does not silently use first-success fallback
    #[test]
    #[cfg(feature = "glr")]
    fn test_conflicted_table_requires_true_glr_runtime() {
        use adze::parser_v4::Parser;
        use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
        use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};

        // Ambiguous grammar:
        //   E -> E E | "a"
        //   source_file -> E
        let mut grammar = Grammar::new("ambiguous_concat".to_string());
        let a = SymbolId(1);
        let e = SymbolId(10);
        let source_file = SymbolId(11);

        grammar.tokens.insert(
            a,
            Token {
                name: "A".to_string(),
                pattern: TokenPattern::String("a".to_string()),
                fragile: false,
            },
        );

        grammar.rules.insert(
            e,
            vec![
                Rule {
                    lhs: e,
                    rhs: vec![Symbol::NonTerminal(e), Symbol::NonTerminal(e)],
                    precedence: None,
                    associativity: None,
                    fields: vec![],
                    production_id: ProductionId(0),
                },
                Rule {
                    lhs: e,
                    rhs: vec![Symbol::Terminal(a)],
                    precedence: None,
                    associativity: None,
                    fields: vec![],
                    production_id: ProductionId(1),
                },
            ],
        );
        grammar.rules.insert(
            source_file,
            vec![Rule {
                lhs: source_file,
                rhs: vec![Symbol::NonTerminal(e)],
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id: ProductionId(2),
            }],
        );

        grammar.set_start_symbol(source_file);

        let first_follow = FirstFollowSets::compute(&grammar).expect("first/follow");
        let parse_table = build_lr1_automaton(&grammar, &first_follow).expect("parse table");
        let conflict_cells = parse_table
            .action_table
            .iter()
            .flatten()
            .filter(|cell| cell.len() > 1)
            .count();
        assert!(
            conflict_cells > 0,
            "test fixture must contain parse conflicts"
        );

        let mut parser = Parser::new(grammar, parse_table, "ambiguous_concat".to_string());
        let err = parser
            .parse_tree_with_error_count("aaa")
            .expect_err("conflicted table should not silently choose first fork branch");

        let message = err.to_string();
        assert!(
            message.contains("GLR conflict encountered in parser_v4"),
            "expected explicit GLR conflict diagnostic, got: {message}"
        );
    }

    /// Test: Conflicting grammar without GLR feature panics
    #[test]
    #[cfg(all(feature = "pure-rust", not(feature = "glr")))]
    #[should_panic(expected = "Grammar has conflicts but GLR feature is not enabled")]
    fn test_conflicting_grammar_requires_glr_feature() {
        // This test documents that attempting to parse a grammar with
        // conflicts using pure-rust (without glr) should panic with
        // a helpful error message.
        //
        // The panic happens in ParserBackend::select(true).
        //
        // This behavior is already tested in parser_selection.rs,
        // but we document it here in the context of parsing.
        use adze::parser_selection::ParserBackend;

        // Simulate a grammar with conflicts
        let _backend = ParserBackend::select(true);
        // Should panic before reaching here
    }
}

/// Architecture documentation tests
///
/// These tests document the expected architecture and serve as
/// living documentation of design decisions.
#[cfg(test)]
mod architecture_tests {
    use adze::parser_selection::ParserBackend;

    /// Document: Backend selection is compile-time
    #[test]
    fn test_backend_selection_is_compile_time() {
        // Parser backend selection happens at compile time via feature flags.
        // This allows:
        // - Zero runtime overhead
        // - Dead code elimination (only one parser compiled in)
        // - Clear error messages at compile time

        #[cfg(feature = "glr")]
        {
            let backend = ParserBackend::select(false);
            assert_eq!(backend, ParserBackend::GLR);
        }

        #[cfg(all(feature = "pure-rust", not(feature = "glr")))]
        {
            let backend = ParserBackend::select(false);
            assert_eq!(backend, ParserBackend::PureRust);
        }
    }
}
