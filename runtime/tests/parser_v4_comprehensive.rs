//! Comprehensive tests for parser_v4 module.
//!
//! Tests Parser construction, arena metrics, ParseNode, ParseError, ParserState.

use adze::parser_v4::*;
use adze_glr_core::{Action, FirstFollowSets, StateId, build_lr1_automaton};
use adze_ir::builder::GrammarBuilder;
use adze_ir::{RuleId, SymbolId};

fn make_parser() -> Parser {
    let mut grammar = GrammarBuilder::new("test")
        .token("num", "[0-9]+")
        .token("plus", "\\+")
        .rule("expr", vec!["num"])
        .rule("expr", vec!["expr", "plus", "num"])
        .start("expr")
        .build();
    grammar.normalize();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).expect("ff");
    let pt = build_lr1_automaton(&grammar, &ff).expect("lr1");
    Parser::new(grammar, pt, "test".to_string())
}

fn make_simple_parser() -> Parser {
    let mut grammar = GrammarBuilder::new("simple")
        .token("a", "a")
        .rule("start", vec!["a"])
        .start("start")
        .build();
    grammar.normalize();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).expect("ff");
    let pt = build_lr1_automaton(&grammar, &ff).expect("lr1");
    Parser::new(grammar, pt, "simple".to_string())
}

fn make_parser_with_single_fork_conflict_cell() -> Parser {
    let mut grammar = GrammarBuilder::new("single_fork_conflict")
        .token("a", "a")
        .rule("start", vec!["a"])
        .start("start")
        .build();
    grammar.normalize();

    let token_symbol = grammar
        .tokens
        .keys()
        .copied()
        .find(|symbol| *symbol != SymbolId(0))
        .expect("test grammar should have one concrete token");
    let ff = FirstFollowSets::compute_normalized(&mut grammar).expect("ff");
    let mut pt = build_lr1_automaton(&grammar, &ff).expect("lr1");
    let token_column = *pt
        .symbol_to_index
        .get(&token_symbol)
        .expect("parse table should index the concrete token");
    pt.action_table[0][token_column] = vec![Action::Fork(vec![
        Action::Shift(StateId(1)),
        Action::Reduce(RuleId(0)),
    ])];

    Parser::new(grammar, pt, "single_fork_conflict".to_string())
}

fn make_subtraction_parser() -> Parser {
    let mut grammar = GrammarBuilder::new("subtraction")
        .token("num", "[0-9]+")
        .token("minus", "-")
        .rule("expr", vec!["num"])
        .rule("expr", vec!["expr", "minus", "num"])
        .start("expr")
        .build();
    grammar.normalize();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).expect("ff");
    let pt = build_lr1_automaton(&grammar, &ff).expect("lr1");
    Parser::new(grammar, pt, "subtraction".to_string())
}

fn count_missing(node: &ParseNode) -> usize {
    let own = usize::from(node.symbol == SymbolId(0) && node.children.is_empty());
    own + node.children.iter().map(count_missing).sum::<usize>()
}

// ── 1. Parser construction ──────────────────────────────────────

#[test]
fn test_parser_new() {
    let p = make_parser();
    let _ = p;
}

#[test]
fn test_parser_simple() {
    let p = make_simple_parser();
    let _ = p;
}

#[test]
fn test_parser_grammar_accessible() {
    let p = make_parser();
    let g = p.grammar();
    assert_eq!(g.name, "test");
}

#[test]
fn test_parser_parse_table_accessible() {
    let p = make_parser();
    let pt = p.parse_table();
    assert!(pt.state_count > 0);
}

#[test]
fn test_parser_v4_rejects_single_action_fork_conflict_before_parsing() {
    let mut p = make_parser_with_single_fork_conflict_cell();

    let error = p
        .parse_tree("")
        .expect_err("single Action::Fork conflict cells require true GLR routing");
    let message = error.to_string();

    assert!(
        message.contains("GLR conflict encountered in parser_v4"),
        "parser_v4 should use the canonical recursive conflict predicate, got: {message}"
    );
}

// ── 2. Arena metrics ────────────────────────────────────────────

#[test]
fn test_initial_arena_metrics() {
    let p = make_parser();
    let metrics = p.arena_metrics();
    assert_eq!(metrics.len(), 0);
}

// ── 3. with_arena_capacity ──────────────────────────────────────

#[test]
fn test_with_arena_capacity() {
    let mut grammar = GrammarBuilder::new("cap")
        .token("x", "x")
        .rule("start", vec!["x"])
        .start("start")
        .build();
    grammar.normalize();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).expect("ff");
    let pt = build_lr1_automaton(&grammar, &ff).expect("lr1");
    let p = Parser::with_arena_capacity(grammar, pt, "cap".to_string(), 4096);
    let metrics = p.arena_metrics();
    assert_eq!(metrics.len(), 0);
}

// ── 4. parse_tree ───────────────────────────────────────────────

#[test]
fn test_parse_tree_complete_subtraction_has_no_error_or_missing() {
    for input in ["1", "1-2", "1-2-3"] {
        let mut p = make_subtraction_parser();
        let (root, errors) = p
            .parse_tree_with_error_count(input)
            .unwrap_or_else(|e| panic!("complete input {input:?} should parse: {e}"));
        assert_eq!(errors, 0, "complete input {input:?} must not error");
        assert_eq!(
            count_missing(&root),
            0,
            "complete input {input:?} must not contain a missing node: {root:?}"
        );
        assert_eq!(root.start_byte, 0);
        assert_eq!(root.end_byte, input.len());
    }
}

#[test]
fn test_parse_tree_with_error_count_exposes_skipped_lexical_errors() {
    let mut parser = make_subtraction_parser();
    for (source, expected_errors) in [("1-@2", 1), ("1-2@", 1), ("1-2", 0)] {
        let (root, errors) = parser.parse_tree_with_error_count(source).unwrap();
        assert_eq!(errors, expected_errors, "{source}");
        let compatibility_root = parser.parse_tree(source).unwrap();
        assert_eq!(compatibility_root.symbol, root.symbol);
        assert_eq!(compatibility_root.start_byte, root.start_byte);
        assert_eq!(compatibility_root.end_byte, root.end_byte);
    }
}

#[test]
fn test_parse_tree_truncated_subtraction_still_has_error_and_missing() {
    for input in ["1-", "1-2-"] {
        let mut p = make_subtraction_parser();
        let (root, errors) = p.parse_tree_with_error_count(input).unwrap_or_else(|e| {
            panic!("truncated input {input:?} should return a partial tree: {e}")
        });
        assert!(
            errors >= 1,
            "truncated input {input:?} must report an error, got {errors}"
        );
        assert!(
            count_missing(&root) >= 1,
            "truncated input {input:?} must contain a missing node: {root:?}"
        );
    }
}

#[test]
fn test_parse_tree_empty_input_still_has_error_and_missing() {
    let mut p = make_subtraction_parser();
    let (root, errors) = p
        .parse_tree_with_error_count("")
        .expect("empty input should return a partial tree");
    assert!(
        errors >= 1,
        "empty input must report an error, got {errors}"
    );
    assert!(
        count_missing(&root) >= 1,
        "empty input must contain a missing node: {root:?}"
    );
}

#[test]
fn test_parse_tree_simple() {
    let mut p = make_simple_parser();
    let result = p.parse_tree("a");
    let _ = result;
}

#[test]
fn test_parse_tree_with_error_count() {
    let mut p = make_simple_parser();
    let result = p.parse_tree_with_error_count("a");
    let _ = result;
}

// ── 5. ParseNode struct ─────────────────────────────────────────

#[test]
fn test_parse_node_construction() {
    let node = ParseNode {
        symbol: SymbolId(1),
        symbol_id: SymbolId(1),
        start_byte: 0,
        end_byte: 5,
        field_name: None,
        alias_symbol_id: None,
        children: Vec::new(),
    };
    assert_eq!(node.symbol, SymbolId(1));
    assert_eq!(node.start_byte, 0);
    assert_eq!(node.end_byte, 5);
    assert!(node.field_name.is_none());
}

#[test]
fn test_parse_node_with_children() {
    let child = ParseNode {
        symbol: SymbolId(2),
        symbol_id: SymbolId(2),
        start_byte: 0,
        end_byte: 3,
        field_name: None,
        alias_symbol_id: None,
        children: Vec::new(),
    };
    let parent = ParseNode {
        symbol: SymbolId(1),
        symbol_id: SymbolId(1),
        start_byte: 0,
        end_byte: 3,
        field_name: None,
        alias_symbol_id: None,
        children: vec![child],
    };
    assert_eq!(parent.children.len(), 1);
    assert_eq!(parent.children[0].symbol, SymbolId(2));
}

#[test]
fn test_parse_node_with_field_name() {
    let node = ParseNode {
        symbol: SymbolId(1),
        symbol_id: SymbolId(1),
        start_byte: 0,
        end_byte: 3,
        field_name: Some("value".to_string()),
        alias_symbol_id: None,
        children: Vec::new(),
    };
    assert_eq!(node.field_name.as_deref(), Some("value"));
}

#[test]
fn test_parse_node_clone() {
    let node = ParseNode {
        symbol: SymbolId(5),
        symbol_id: SymbolId(5),
        start_byte: 10,
        end_byte: 20,
        field_name: Some("test".to_string()),
        alias_symbol_id: None,
        children: Vec::new(),
    };
    let cloned = node.clone();
    assert_eq!(cloned.symbol, node.symbol);
    assert_eq!(cloned.start_byte, node.start_byte);
}

#[test]
fn test_parse_node_debug() {
    let node = ParseNode {
        symbol: SymbolId(1),
        symbol_id: SymbolId(1),
        start_byte: 0,
        end_byte: 1,
        field_name: None,
        alias_symbol_id: None,
        children: Vec::new(),
    };
    let debug = format!("{:?}", node);
    assert!(debug.contains("ParseNode"));
}

// ── 6. ParseError enum ─────────────────────────────────────────

#[test]
fn test_parse_error_no_language() {
    let err = ParseError::NoLanguage;
    let msg = format!("{}", err);
    assert!(msg.to_lowercase().contains("language"), "got: {}", msg);
}

#[test]
fn test_parse_error_lexer_error() {
    let err = ParseError::LexerError("bad token".to_string());
    let msg = format!("{}", err);
    assert!(msg.contains("bad token"));
}

#[test]
fn test_parse_error_parser_error() {
    let err = ParseError::ParserError("syntax error".to_string());
    let msg = format!("{}", err);
    assert!(msg.contains("syntax error"));
}

#[test]
fn test_parse_error_invalid_action() {
    let err = ParseError::InvalidAction("unknown action".to_string());
    let msg = format!("{}", err);
    assert!(msg.contains("unknown action"));
}

#[test]
fn test_parse_error_unexpected_token() {
    let err = ParseError::UnexpectedToken {
        expected: vec!["num".to_string()],
        got: "plus".to_string(),
    };
    let msg = format!("{}", err);
    assert!(msg.contains("plus"));
}

#[test]
fn test_parse_error_debug() {
    let err = ParseError::NoLanguage;
    let debug = format!("{:?}", err);
    assert!(debug.contains("NoLanguage"));
}

// ── 7. ParserState ──────────────────────────────────────────────

#[test]
fn test_parser_state_empty_stack() {
    let state = ParserState {
        stack: Vec::new(),
        position: 0,
    };
    assert!(state.stack.is_empty());
    assert_eq!(state.position, 0);
}

#[test]
fn test_parser_state_with_items() {
    let state = ParserState {
        stack: vec![(StateId(0), None), (StateId(1), None)],
        position: 5,
    };
    assert_eq!(state.stack.len(), 2);
    assert_eq!(state.position, 5);
}

#[test]
fn test_parser_state_clone() {
    let state = ParserState {
        stack: vec![(StateId(0), None)],
        position: 10,
    };
    let cloned = state.clone();
    assert_eq!(cloned.position, state.position);
    assert_eq!(cloned.stack.len(), state.stack.len());
}

// ── 8. Deep parse tree ──────────────────────────────────────────

#[test]
fn test_deep_parse_node_tree() {
    let mut node = ParseNode {
        symbol: SymbolId(10),
        symbol_id: SymbolId(10),
        start_byte: 0,
        end_byte: 1,
        field_name: None,
        alias_symbol_id: None,
        children: Vec::new(),
    };
    for i in (0..10u16).rev() {
        node = ParseNode {
            symbol: SymbolId(i),
            symbol_id: SymbolId(i),
            start_byte: 0,
            end_byte: 1,
            field_name: None,
            alias_symbol_id: None,
            children: vec![node],
        };
    }
    assert_eq!(node.symbol, SymbolId(0));
    let mut depth = 0;
    let mut cur = &node;
    while !cur.children.is_empty() {
        cur = &cur.children[0];
        depth += 1;
    }
    assert_eq!(depth, 10);
}

// ── 9. Multiple parses ──────────────────────────────────────────

#[test]
fn test_multiple_parses_same_parser() {
    let mut p = make_simple_parser();
    let _ = p.parse_tree("a");
    let _ = p.parse_tree("a");
}

// ── 10. Wide parse tree ─────────────────────────────────────────

#[test]
fn test_wide_parse_node_tree() {
    let children: Vec<ParseNode> = (0..20u16)
        .map(|i| ParseNode {
            symbol: SymbolId(i),
            symbol_id: SymbolId(i),
            start_byte: i as usize,
            end_byte: (i + 1) as usize,
            field_name: None,
            alias_symbol_id: None,
            children: Vec::new(),
        })
        .collect();
    let parent = ParseNode {
        symbol: SymbolId(100),
        symbol_id: SymbolId(100),
        start_byte: 0,
        end_byte: 20,
        field_name: None,
        alias_symbol_id: None,
        children,
    };
    assert_eq!(parent.children.len(), 20);
}
