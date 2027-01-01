//! Tests for Tree-sitter compatibility Node metadata methods
//! These tests validate the new Node implementation methods added in PR #58

#[cfg(feature = "ts-compat")]
mod ts_compat_tests {
    use adze::ts_compat::{Language, Parser, Point};
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};
    use std::sync::Arc;

    fn create_test_language() -> Arc<Language> {
        let mut grammar = Grammar::new("test".to_string());

        // Add tokens for testing
        let number_id = SymbolId(1);
        let expr_id = SymbolId(2);

        // Token definitions
        grammar.tokens.insert(
            number_id,
            Token {
                name: "number".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );

        // Rule: expr -> number
        let rule = Rule {
            lhs: expr_id,
            rhs: vec![Symbol::Terminal(number_id)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        };
        grammar.add_rule(rule);

        // Add rule names for symbol lookup
        grammar.rule_names.insert(expr_id, "expression".to_string());
        grammar.rule_names.insert(number_id, "number".to_string());

        grammar.set_start_symbol(expr_id);

        // Build the parse table using the GLR core
        let first_follow_sets = FirstFollowSets::compute(&grammar).unwrap();
        let parse_table = build_lr1_automaton(&grammar, &first_follow_sets).unwrap();

        Arc::new(Language::new("test", grammar, parse_table))
    }

    #[test]
    fn test_node_kind_returns_correct_type() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        // Parse simple input
        let tree = parser.parse("123", None).expect("Parse should succeed");
        let root = tree.root_node();

        // The complete reduction is rooted at the declared start rule.
        // The matched token remains visible as its only child (#1344).
        assert_eq!(tree.error_count(), 0);
        assert_eq!(tree.root_kind(), "expression");
        assert_eq!(root.kind(), "expression");
        assert_eq!(root.grammar_id(), 2);
        let number = root.child(0).unwrap();
        assert_eq!(number.kind(), "number");
        assert_eq!(number.kind_id(), 1);
        assert_eq!(number.utf8_text(b"123").unwrap(), "123");
    }

    #[test]
    fn test_node_byte_positions() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        let source = "123";
        let tree = parser.parse(source, None).expect("Parse should succeed");
        let root = tree.root_node();

        // Root node should span the entire source
        assert_eq!(root.start_byte(), 0, "Root node should start at byte 0");
        assert_eq!(
            root.end_byte(),
            source.len(),
            "Root node should end at source length"
        );
    }

    #[test]
    fn test_node_positions() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        // Test single line
        let tree = parser.parse("123", None).expect("Parse should succeed");
        let root = tree.root_node();

        assert_eq!(
            root.start_position(),
            Point { row: 0, column: 0 },
            "Root should start at (0, 0)"
        );
        assert_eq!(
            root.end_position(),
            Point { row: 0, column: 3 },
            "Root should end at (0, 3)"
        );
    }

    #[test]
    fn test_node_positions_multiline() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        // This fixture parses the leading number token and reports that token's
        // real range instead of synthesizing a full-source root range.
        let source = "123\n456\n789";
        if let Some(tree) = parser.parse(source, None) {
            let root = tree.root_node();

            assert_eq!(root.start_position(), Point { row: 0, column: 0 });
            assert_eq!(root.end_position(), Point { row: 0, column: 3 });
        }
    }

    #[test]
    fn test_node_child_count() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        let tree = parser.parse("123", None).expect("Parse should succeed");
        let root = tree.root_node();

        assert_eq!(root.kind(), "expression");
        assert_eq!(root.child_count(), 1);
        let number = root.child(0).unwrap();
        assert_eq!(number.kind(), "number");
        assert_eq!(number.child_count(), 0);
    }

    #[test]
    fn test_node_child_access() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        let tree = parser.parse("123", None).expect("Parse should succeed");
        let root = tree.root_node();

        let number = root.child(0).expect("expression contains a number");
        assert_eq!(number.kind(), "number");
        assert_eq!(number.parent().unwrap().kind_id(), root.kind_id());
        assert!(
            number.child(0).is_none(),
            "leaf child access should be None"
        );
        assert!(root.child(1).is_none(), "out-of-range child is None");
    }

    #[test]
    fn test_node_error_detection() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        // Test parse result - check error states work correctly
        let tree = parser.parse("123", None).expect("Parse should succeed");
        let root = tree.root_node();

        assert_eq!(tree.error_count(), 0);
        assert!(!tree.has_errors());
        assert!(!root.has_error());
        assert!(!root.is_error());
        assert!(!root.is_missing());
    }

    #[test]
    fn test_node_byte_range() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        let source = "12345";
        let tree = parser.parse(source, None).expect("Parse should succeed");
        let root = tree.root_node();

        let range = root.byte_range();
        assert_eq!(range, 0..5, "Byte range should cover entire source");
    }

    #[test]
    fn test_node_text_extraction() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        let source = "67890";
        let tree = parser.parse(source, None).expect("Parse should succeed");
        let root = tree.root_node();

        // Test UTF-8 text extraction
        let text = root
            .utf8_text(source.as_bytes())
            .expect("Should be valid UTF-8");
        assert_eq!(text, source, "Extracted text should match source");

        // Test string text extraction
        let text_string = root.text(source.as_bytes());
        assert_eq!(text_string, source, "Extracted string should match source");
    }

    #[test]
    fn test_node_empty_source() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        let tree = parser.parse("", None).expect("recoverable empty input");
        let root = tree.root_node();
        assert_eq!(root.grammar_id(), 2);
        assert_eq!(root.byte_range(), 0..0);
        assert_eq!(tree.error_count(), 1);
        assert!(root.has_error());
        assert!(!root.is_error());
        assert!(!root.is_missing());
        assert_eq!(root.child_count(), 1);
        let missing = root.child(0).unwrap();
        assert!(!missing.is_error());
        assert!(missing.is_missing());
        assert_eq!(missing.byte_range(), 0..0);
    }

    #[test]
    fn test_node_unicode_text() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        // Test with unicode content - might not parse successfully due to grammar, but shouldn't crash
        let unicode_source = "123🦀456";
        if let Some(tree) = parser.parse(unicode_source, None) {
            let root = tree.root_node();

            // The parse node covers the leading number token before invalid
            // Unicode input, so ranges are node-local rather than full-source.
            assert_eq!(root.start_byte(), 0);
            assert_eq!(root.end_byte(), 3);

            let extracted = root.text(unicode_source.as_bytes());
            assert_eq!(extracted, "123");
        }
    }

    #[test]
    fn test_node_api_compatibility() {
        // Test that the Node API matches Tree-sitter expectations
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        let tree = parser.parse("789", None).expect("Parse should succeed");
        let root = tree.root_node();

        // All methods should be callable without panicking
        let _ = root.language();
        let _ = root.kind();
        let _ = root.kind_id();
        let _ = root.grammar_id();
        let _ = root.grammar_name();
        let _ = root.start_byte();
        let _ = root.end_byte();
        let _ = root.start_position();
        let _ = root.end_position();
        let _ = root.range();
        let _ = root.child_count();
        let _ = root.descendant_count();
        let _ = root.child(0);
        let _ = root.first_child_for_byte(0);
        let _ = root.first_named_child_for_byte(0);
        let _ = root.is_extra();
        let _ = root.is_error();
        let _ = root.is_missing();
        let _ = root.has_error();
        let _ = root.byte_range();
        let _ = root.utf8_text(b"test");
        let _ = root.text(b"test");
    }

    #[test]
    fn test_debug_implementation() {
        let language = create_test_language();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("Failed to set language");

        let tree = parser.parse("999", None).expect("Parse should succeed");
        let root = tree.root_node();

        // Should be able to debug print
        let debug_str = format!("{:?}", root);
        assert!(!debug_str.is_empty(), "Debug output should not be empty");

        // Should contain some meaningful information
        assert!(
            debug_str.contains("Node"),
            "Debug output should contain 'Node'"
        );
    }
}
