//! Regression witness: truncated input must root the partial tree at the
//! grammar start symbol, not at the top-of-stack terminal (#875/#898).

use adze::parser_v4::{ParseNode, Parser};
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::SymbolId;
use adze_ir::builder::GrammarBuilder;

fn build_parser(grammar: &mut adze_ir::Grammar) -> Parser {
    grammar.normalize();
    let ff = FirstFollowSets::compute_normalized(grammar).expect("ff");
    let pt = build_lr1_automaton(grammar, &ff).expect("lr1");
    Parser::new(grammar.clone(), pt, grammar.name.clone())
}

fn rule_symbol(grammar: &adze_ir::Grammar, name: &str) -> SymbolId {
    grammar
        .find_symbol_by_name(name)
        .unwrap_or_else(|| panic!("rule symbol {name}"))
}
fn token_symbol(grammar: &adze_ir::Grammar, name: &str) -> SymbolId {
    grammar
        .tokens
        .iter()
        .find(|(_, t)| t.name == name)
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("token {name}"))
}

fn arithmetic() -> (Parser, SymbolId, SymbolId) {
    let mut g = GrammarBuilder::new("arith")
        .token("num", "[0-9]+")
        .token("minus", "-")
        .token("plus", "\\+")
        .rule("expr", vec!["num"])
        .rule("expr", vec!["expr", "minus", "num"])
        .rule("expr", vec!["expr", "plus", "num"])
        .start("expr")
        .build();
    let start = rule_symbol(&g, "expr");
    let minus = token_symbol(&g, "minus");
    (build_parser(&mut g), start, minus)
}

fn list_parser() -> (Parser, SymbolId, SymbolId) {
    let mut g = GrammarBuilder::new("listg")
        .token("num", "[0-9]+")
        .token("comma", ",")
        .rule("list", vec!["num"])
        .rule("list", vec!["list", "comma", "num"])
        .start("list")
        .build();
    let start = rule_symbol(&g, "list");
    let comma = token_symbol(&g, "comma");
    (build_parser(&mut g), start, comma)
}

fn pair_parser() -> (Parser, SymbolId) {
    let mut g = GrammarBuilder::new("pairg")
        .token("a", "a")
        .token("b", "b")
        .rule("pair", vec!["a", "b"])
        .start("pair")
        .build();
    let start = rule_symbol(&g, "pair");
    (build_parser(&mut g), start)
}

fn missing_nodes<'a>(node: &'a ParseNode, out: &mut Vec<&'a ParseNode>) {
    if node.symbol == SymbolId(0) && node.start_byte == node.end_byte {
        out.push(node);
    }
    for c in &node.children {
        missing_nodes(c, out);
    }
}
fn flatten_symbols(node: &ParseNode, out: &mut Vec<SymbolId>) {
    out.push(node.symbol);
    for c in &node.children {
        flatten_symbols(c, out);
    }
}
fn signature(node: &ParseNode) -> String {
    let kids: Vec<String> = node.children.iter().map(signature).collect();
    format!(
        "({}:{}-{}[{}])",
        node.symbol.0,
        node.start_byte,
        node.end_byte,
        kids.join(",")
    )
}

#[test]
fn truncated_minus_root_is_start_not_minus() {
    let (mut p, start, minus) = arithmetic();
    let (root, errors) = p.parse_tree_with_error_count("1-").expect("partial tree");
    assert!(
        errors >= 1,
        "truncated input must keep error fact, got {errors}"
    );
    assert_eq!(
        root.symbol,
        start,
        "root must be start symbol, sig={}",
        signature(&root)
    );
    assert_ne!(root.symbol, minus);
    // Partial facts preserved in order: an expr child and the minus terminal.
    let mut flat = Vec::new();
    flatten_symbols(&root, &mut flat);
    assert!(flat.contains(&minus), "minus must be preserved: {flat:?}");
    assert_eq!(root.start_byte, 0);
    assert_eq!(root.end_byte, 2);
    let mut missing = Vec::new();
    missing_nodes(&root, &mut missing);
    assert_eq!(
        missing.len(),
        1,
        "one missing node at EOF, sig={}",
        signature(&root)
    );
    assert_eq!((missing[0].start_byte, missing[0].end_byte), (2, 2));
}

#[test]
fn truncated_comma_root_is_start_across_grammar() {
    let (mut p, start, comma) = list_parser();
    let (root, errors) = p.parse_tree_with_error_count("7,").expect("partial tree");
    assert!(errors >= 1);
    assert_eq!(root.symbol, start, "sig={}", signature(&root));
    assert_ne!(root.symbol, comma);
    let mut missing = Vec::new();
    missing_nodes(&root, &mut missing);
    assert_eq!(missing.len(), 1);
}

#[test]
fn truncated_single_token_root_is_start() {
    let (mut p, start) = pair_parser();
    let (root, errors) = p.parse_tree_with_error_count("a").expect("partial tree");
    assert!(errors >= 1);
    assert_eq!(root.symbol, start, "sig={}", signature(&root));
    assert_eq!(
        root.children.len(),
        2,
        "a + missing, sig={}",
        signature(&root)
    );
    let mut missing = Vec::new();
    missing_nodes(&root, &mut missing);
    assert_eq!(missing.len(), 1);
}

#[test]
fn truncated_deep_stack_root_is_start_in_order() {
    let (mut p, start, _) = arithmetic();
    let (root, errors) = p.parse_tree_with_error_count("1-2-").expect("partial tree");
    assert!(errors >= 1);
    assert_eq!(root.symbol, start, "sig={}", signature(&root));
    assert_eq!((root.start_byte, root.end_byte), (0, 4));
    let spans: Vec<(usize, usize)> = root
        .children
        .iter()
        .map(|c| (c.start_byte, c.end_byte))
        .collect();
    assert!(
        spans.windows(2).all(|w| w[0].0 <= w[1].0),
        "partial nodes preserved in stack order: {spans:?} sig={}",
        signature(&root)
    );
    let mut missing = Vec::new();
    missing_nodes(&root, &mut missing);
    assert_eq!(missing.len(), 1);
    assert_eq!((missing[0].start_byte, missing[0].end_byte), (4, 4));
}

#[test]
fn truncated_root_is_deterministic() {
    let (mut p1, _, _) = arithmetic();
    let (mut p2, _, _) = arithmetic();
    let (r1, e1) = p1.parse_tree_with_error_count("1-").unwrap();
    let (r2, e2) = p2.parse_tree_with_error_count("1-").unwrap();
    assert_eq!(e1, e2);
    assert_eq!(signature(&r1), signature(&r2));
}

#[test]
fn mid_input_error_root_is_start_without_missing() {
    let (mut p, start, _) = arithmetic();
    let (root, errors) = p.parse_tree_with_error_count("1-+").expect("partial tree");
    assert!(errors >= 1);
    assert_eq!(root.symbol, start, "sig={}", signature(&root));
    let mut missing = Vec::new();
    missing_nodes(&root, &mut missing);
    assert!(
        missing.is_empty(),
        "no EOF missing for mid-input error: {}",
        signature(&root)
    );
}

fn accept_parser() -> (Parser, SymbolId) {
    // Hand-built table with a real Accept action on EOF (state 2), so the
    // valid path does not go through partial_error_tree at all.
    use adze_glr_core::{Action, GotoIndexing, ParseRule, ParseTable, StateId, SymbolMetadata};
    let eof = SymbolId(0);
    let newline = SymbolId(1);
    let root = SymbolId(2);
    let mut grammar = adze_ir::Grammar {
        name: "acceptg".to_string(),
        ..Default::default()
    };
    grammar.tokens.insert(
        newline,
        adze_ir::Token {
            name: "newline".to_string(),
            pattern: adze_ir::TokenPattern::String("\n".to_string()),
            fragile: false,
        },
    );
    grammar.set_start_symbol(root);
    let mut symbol_to_index = std::collections::BTreeMap::new();
    symbol_to_index.insert(eof, 0);
    symbol_to_index.insert(newline, 1);
    symbol_to_index.insert(root, 2);
    let mut action_table = vec![vec![vec![Action::Error]; 3]; 3];
    action_table[0][1] = vec![Action::Shift(StateId(1))];
    action_table[1][0] = vec![Action::Reduce(adze_ir::RuleId(0))];
    action_table[2][0] = vec![Action::Accept];
    let mut goto_table = vec![vec![StateId(0); 3]; 3];
    goto_table[0][2] = StateId(2);
    let meta = |id: SymbolId, name: &str, term: bool| SymbolMetadata {
        name: name.to_string(),
        is_visible: true,
        is_named: !term,
        is_supertype: false,
        is_terminal: term,
        is_extra: false,
        is_fragile: false,
        symbol_id: id,
    };
    let pt = ParseTable {
        action_table,
        goto_table,
        symbol_metadata: vec![
            meta(eof, "EOF", true),
            meta(newline, "NL", true),
            meta(root, "Root", false),
        ],
        state_count: 3,
        symbol_count: 3,
        symbol_to_index,
        index_to_symbol: vec![eof, newline, root],
        external_scanner_states: vec![vec![false]; 3],
        rules: vec![ParseRule {
            lhs: root,
            rhs_len: 1,
        }],
        nonterminal_to_index: std::collections::BTreeMap::new(),
        goto_indexing: GotoIndexing::NonterminalMap,
        eof_symbol: eof,
        start_symbol: root,
        grammar: grammar.clone(),
        initial_state: StateId(0),
        token_count: 1,
        external_token_count: 0,
        lex_modes: vec![],
        extras: vec![],
        dynamic_prec_by_rule: vec![],
        rule_assoc_by_rule: vec![],
        alias_sequences: vec![],
        field_names: vec![],
        field_map: std::collections::BTreeMap::new(),
    };
    (Parser::new(grammar, pt, "acceptg".to_string()), root)
}

#[test]
fn valid_input_unaffected() {
    let (mut p, start) = accept_parser();
    let (root, _errors) = p.parse_tree_with_error_count("\n").expect("valid");
    assert_eq!(root.symbol, start);
    let mut missing = Vec::new();
    missing_nodes(&root, &mut missing);
    assert!(
        missing.is_empty(),
        "valid input has no missing nodes: {}",
        signature(&root)
    );
    assert_eq!((root.start_byte, root.end_byte), (0, 1));
    assert_eq!(_errors, 0);
}

#[test]
fn empty_input_root_is_start_with_missing() {
    let (mut p, start, _) = arithmetic();
    let (root, errors) = p.parse_tree_with_error_count("").expect("partial tree");
    assert!(errors >= 1);
    assert_eq!(root.symbol, start, "sig={}", signature(&root));
    let mut missing = Vec::new();
    missing_nodes(&root, &mut missing);
    assert_eq!(missing.len(), 1);
}

#[test]
fn test_rejected_first_token_preserves_start_without_eof_missing() {
    let (mut parser, start, _) = arithmetic();
    let (root, errors) = parser
        .parse_tree_with_error_count("+1")
        .expect("partial tree");
    assert_eq!(errors, 1);
    assert_eq!(root.symbol, start);
    assert_eq!((root.start_byte, root.end_byte), (0, 0));
    assert!(
        root.children.is_empty(),
        "no input was shifted and EOF was not reached: {}",
        signature(&root)
    );
}
