//! Parse a small arithmetic grammar with `parser_v4` and a generated table.

use adze::parser_v4::{ParseNode, Parser};
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::*;

fn create_simple_arithmetic_grammar() -> Grammar {
    let mut grammar = Grammar {
        name: "arithmetic".to_string(),
        rules: indexmap::IndexMap::new(),
        tokens: indexmap::IndexMap::new(),
        precedences: vec![],
        conflicts: vec![],
        externals: vec![],
        extras: vec![],
        fields: indexmap::IndexMap::new(),
        supertypes: vec![],
        inline_rules: vec![],
        alias_sequences: indexmap::IndexMap::new(),
        production_ids: indexmap::IndexMap::new(),
        rule_names: indexmap::IndexMap::new(),
        max_alias_sequence_length: 0,
        symbol_registry: None,
        word_token: None,
        lexical_metadata: indexmap::IndexMap::new(),
        start_symbol: None,
        document_start_symbol: None,
        wrapper_token_relations: indexmap::IndexMap::new(),
        optional_origins: indexmap::IndexMap::new(),
        optional_field_origins: Vec::new(),
        repeat_field_origins: Vec::new(),
    };

    // Define symbol IDs
    let _eof_id = SymbolId(0);
    let num_id = SymbolId(1);
    let plus_id = SymbolId(2);
    let expr_id = SymbolId(3);

    // Add tokens
    grammar.tokens.insert(
        num_id,
        Token {
            name: "number".to_string(),
            pattern: TokenPattern::Regex(r"\d+".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        plus_id,
        Token {
            name: "plus".to_string(),
            pattern: TokenPattern::String("+".to_string()),
            fragile: false,
        },
    );

    // Add rules
    // Rule 0: expr -> number
    let rule0 = Rule {
        lhs: expr_id,
        rhs: vec![Symbol::Terminal(num_id)],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(0),
    };

    // Rule 1: expr -> expr + expr
    let rule1 = Rule {
        lhs: expr_id,
        rhs: vec![
            Symbol::NonTerminal(expr_id),
            Symbol::Terminal(plus_id),
            Symbol::NonTerminal(expr_id),
        ],
        precedence: Some(PrecedenceKind::Static(1)),
        associativity: Some(Associativity::Left),
        fields: vec![],
        production_id: ProductionId(1),
    };

    grammar.rules.entry(expr_id).or_default().push(rule0);
    grammar.rules.entry(expr_id).or_default().push(rule1);

    grammar.production_ids.insert(RuleId(0), ProductionId(0));
    grammar.production_ids.insert(RuleId(1), ProductionId(1));
    grammar.set_start_symbol(expr_id);

    grammar
}

fn parse(source: &str) -> ParseNode {
    let mut grammar = create_simple_arithmetic_grammar();
    let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &sets).unwrap();
    Parser::new(grammar, table, "test".to_string())
        .parse_tree(source)
        .unwrap_or_else(|error| panic!("{source:?}: {error}"))
}

/// Child symbols and byte ranges.
fn children(node: &ParseNode) -> Vec<(u16, usize, usize)> {
    node.children
        .iter()
        .map(|child| (child.symbol.0, child.start_byte, child.end_byte))
        .collect()
}

#[test]
fn test_parse_number() {
    let root = parse("42");
    assert_eq!(root.symbol.0, 3); // expr
    assert_eq!(children(&root), [(1, 0, 2)]);
}

#[test]
fn test_parse_addition() {
    let root = parse("1+2");
    assert_eq!(root.symbol.0, 3); // expr
    assert_eq!(children(&root), [(3, 0, 1), (2, 1, 2), (3, 2, 3)]);
}

#[test]
fn test_parse_addition_groups_from_the_left() {
    let root = parse("1+2+3");
    assert_eq!(children(&root), [(3, 0, 3), (2, 3, 4), (3, 4, 5)]);
}

#[test]
fn test_parse_with_whitespace() {
    // The lexer should skip whitespace
    let root = parse("1 + 2");
    assert_eq!(root.symbol.0, 3); // expr
    assert_eq!(children(&root), [(3, 0, 1), (2, 2, 3), (3, 4, 5)]);
}
