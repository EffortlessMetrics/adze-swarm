// Test deep parentheses nesting
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};

// Import internal modules for testing
#[path = "../src/error_recovery.rs"]
mod error_recovery;
#[path = "../src/glr_lexer.rs"]
mod glr_lexer;
#[path = "../src/glr_parser.rs"]
mod glr_parser;
#[path = "../src/subtree.rs"]
mod subtree;

use glr_lexer::GLRLexer;
use glr_parser::GLRParser;

fn create_simple_grammar() -> Grammar {
    let mut grammar = Grammar::new("simple".to_string());

    // Terminals
    let num_id = SymbolId(1);
    let lparen_id = SymbolId(2);
    let rparen_id = SymbolId(3);

    grammar.tokens.insert(
        num_id,
        Token {
            name: "number".to_string(),
            pattern: TokenPattern::Regex(r"\d+".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        lparen_id,
        Token {
            name: "lparen".to_string(),
            pattern: TokenPattern::String("(".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        rparen_id,
        Token {
            name: "rparen".to_string(),
            pattern: TokenPattern::String(")".to_string()),
            fragile: false,
        },
    );

    // Non-terminal
    let expr_id = SymbolId(10);
    grammar.rule_names.insert(expr_id, "expr".to_string());

    // Rules
    // Rule 1: expr → number
    grammar.add_rule(Rule {
        lhs: expr_id,
        rhs: vec![Symbol::Terminal(num_id)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(0),
        fields: vec![],
    });

    // Rule 2: expr → ( expr )
    grammar.add_rule(Rule {
        lhs: expr_id,
        rhs: vec![
            Symbol::Terminal(lparen_id),
            Symbol::NonTerminal(expr_id),
            Symbol::Terminal(rparen_id),
        ],
        precedence: None,
        associativity: None,
        production_id: ProductionId(1),
        fields: vec![],
    });

    grammar.set_start_symbol(expr_id);
    grammar
}

#[test]
fn test_very_deep_parentheses() {
    let grammar = create_simple_grammar();
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let parse_table = build_lr1_automaton(&grammar, &first_follow).unwrap();
    for depth in [1, 5, 10, 20, 50, 100, 200, 500] {
        let input = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        let mut parser = GLRParser::new(parse_table.clone(), grammar.clone());
        let mut lexer = GLRLexer::new(&grammar, input.clone()).unwrap();
        let tokens = lexer.tokenize_all();
        assert_eq!(tokens.len(), input.len());
        for token in &tokens {
            parser.process_token(token.symbol_id, &token.text, token.byte_offset);
        }
        parser.process_eof(input.len());

        let root = parser.finish().unwrap();
        let mut expr = &root;
        for left in 0..depth {
            let right = input.len() - left - 1;
            assert_eq!(expr.node.symbol_id, SymbolId(10));
            assert_eq!(expr.node.byte_range, left..right + 1);
            let [open, inner, close] = expr.children.as_slice() else {
                panic!("expected three children at level {left} of {depth}");
            };
            assert_eq!(open.subtree.node.symbol_id, SymbolId(2));
            assert_eq!(open.subtree.node.byte_range, left..left + 1);
            assert_eq!(close.subtree.node.symbol_id, SymbolId(3));
            assert_eq!(close.subtree.node.byte_range, right..right + 1);
            expr = &inner.subtree;
        }
        assert_eq!(expr.node.symbol_id, SymbolId(10));
        assert_eq!(expr.node.byte_range, depth..depth + 1);
        assert_eq!(expr.children.len(), 1);
        let number = &expr.children[0].subtree;
        assert_eq!(number.node.symbol_id, SymbolId(1));
        assert_eq!(number.node.byte_range, depth..depth + 1);
        assert!(number.children.is_empty());
    }
}
