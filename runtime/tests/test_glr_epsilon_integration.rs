// Test epsilon (empty) productions in GLR parser

use adze::glr_lexer::GLRLexer;
use adze::glr_parser::GLRParser;
use adze::subtree::Subtree;
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};
use std::sync::Arc;

fn create_epsilon_grammar() -> Grammar {
    let mut grammar = Grammar::new("epsilon_test".to_string());

    // Tokens
    let a_id = SymbolId(1);
    let b_id = SymbolId(2);

    grammar.tokens.insert(
        a_id,
        Token {
            name: "a".to_string(),
            pattern: TokenPattern::String("a".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        b_id,
        Token {
            name: "b".to_string(),
            pattern: TokenPattern::String("b".to_string()),
            fragile: false,
        },
    );

    // Non-terminals
    let s_id = SymbolId(10); // S
    let opt_id = SymbolId(11); // Optional

    grammar.rule_names.insert(s_id, "S".to_string());
    grammar.rule_names.insert(opt_id, "Optional".to_string());

    // Rules:
    // S → Optional a Optional b
    grammar
        .rules
        .entry(s_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: s_id,
            rhs: vec![
                Symbol::NonTerminal(opt_id),
                Symbol::Terminal(a_id),
                Symbol::NonTerminal(opt_id),
                Symbol::Terminal(b_id),
            ],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
            fields: vec![],
        });

    // Optional → 'a'
    grammar
        .rules
        .entry(opt_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: opt_id,
            rhs: vec![Symbol::Terminal(a_id)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(1),
            fields: vec![],
        });

    // Optional → ε (empty)
    grammar
        .rules
        .entry(opt_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: opt_id,
            rhs: vec![], // Empty production
            precedence: None,
            associativity: None,
            production_id: ProductionId(2),
            fields: vec![],
        });

    grammar.set_start_symbol(s_id);
    grammar
}

fn parse_with_grammar(grammar: &Grammar, input: &str) -> Option<Arc<Subtree>> {
    // Generate parse table
    let first_follow = FirstFollowSets::compute(grammar).unwrap();
    let table = build_lr1_automaton(grammar, &first_follow).unwrap();

    // Create parser
    let mut parser = GLRParser::new(table, grammar.clone());

    // Tokenize
    let mut lexer = GLRLexer::new(grammar, input.to_string()).unwrap();
    let tokens = lexer.tokenize_all();

    // Parse
    parser.reset();
    for token in &tokens {
        parser.process_token(token.symbol_id, &token.text, token.byte_offset);
    }
    parser.process_eof(
        tokens
            .last()
            .map(|t| t.byte_offset + t.text.len())
            .unwrap_or(0),
    );
    parser.finish().ok()
}

#[test]
fn test_epsilon_productions() {
    for empty in [vec![], vec![Symbol::Epsilon]] {
        let mut grammar = create_epsilon_grammar();
        grammar.rules.get_mut(&SymbolId(11)).unwrap()[1].rhs = empty;
        // S → Optional a Optional b, Optional → a | ε. There is exactly
        // one b, even when both optional children consume an a.
        for input in ["ab", "aab", "aaab"] {
            let tree = parse_with_grammar(&grammar, input).expect("valid optional children");
            assert_eq!(tree.node.symbol_id, SymbolId(10));
            assert_eq!(tree.node.byte_range, 0..input.len());
            let mut offset = 0;
            let expected = [SymbolId(11), SymbolId(1), SymbolId(11), SymbolId(2)];
            assert_eq!(tree.children.len(), expected.len());
            for (edge, symbol) in tree.children.iter().zip(expected) {
                let child = &edge.subtree;
                assert_eq!(child.node.symbol_id, symbol);
                let width = if symbol == SymbolId(11) {
                    child.children.len()
                } else {
                    1
                };
                assert_eq!(child.node.byte_range, offset..offset + width);
                offset += width;
            }
            assert_eq!(offset, input.len());
        }
        assert!(parse_with_grammar(&grammar, "aabb").is_none());
    }
}

#[test]
fn test_multiple_epsilon_paths() {
    let mut grammar = Grammar::new("multi_epsilon".to_string());

    // Token 'x'
    let x_id = SymbolId(1);
    grammar.tokens.insert(
        x_id,
        Token {
            name: "x".to_string(),
            pattern: TokenPattern::String("x".to_string()),
            fragile: false,
        },
    );

    // Non-terminals
    let s_id = SymbolId(10);
    let a_id = SymbolId(11);
    let b_id = SymbolId(12);

    grammar.rule_names.insert(s_id, "S".to_string());
    grammar.rule_names.insert(a_id, "A".to_string());
    grammar.rule_names.insert(b_id, "B".to_string());

    // S → A B
    grammar
        .rules
        .entry(s_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: s_id,
            rhs: vec![Symbol::NonTerminal(a_id), Symbol::NonTerminal(b_id)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
            fields: vec![],
        });

    // A → x
    grammar
        .rules
        .entry(a_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: a_id,
            rhs: vec![Symbol::Terminal(x_id)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(1),
            fields: vec![],
        });

    // A → ε
    grammar
        .rules
        .entry(a_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: a_id,
            rhs: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(2),
            fields: vec![],
        });

    // B → x
    grammar
        .rules
        .entry(b_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: b_id,
            rhs: vec![Symbol::Terminal(x_id)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(3),
            fields: vec![],
        });

    // B → ε
    grammar
        .rules
        .entry(b_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: b_id,
            rhs: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(4),
            fields: vec![],
        });

    grammar.set_start_symbol(s_id);

    // Test parsing different inputs
    let tree = parse_with_grammar(&grammar, "");
    assert!(tree.is_some(), "Failed to parse empty string with A→ε, B→ε");

    let tree = parse_with_grammar(&grammar, "x");
    assert!(
        tree.is_some(),
        "Failed to parse 'x' (ambiguous: could be A→x,B→ε or A→ε,B→x)"
    );

    let tree = parse_with_grammar(&grammar, "xx");
    assert!(tree.is_some(), "Failed to parse 'xx' with A→x, B→x");
}

fn list_grammar() -> Grammar {
    let mut grammar = Grammar::new("epsilon_recursion".to_string());

    // Token 'a'
    let a_id = SymbolId(1);
    grammar.tokens.insert(
        a_id,
        Token {
            name: "a".to_string(),
            pattern: TokenPattern::String("a".to_string()),
            fragile: false,
        },
    );

    // Non-terminal List
    let list_id = SymbolId(10);
    grammar.rule_names.insert(list_id, "List".to_string());

    // List → List a
    grammar
        .rules
        .entry(list_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: list_id,
            rhs: vec![Symbol::NonTerminal(list_id), Symbol::Terminal(a_id)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
            fields: vec![],
        });

    // List → ε
    grammar
        .rules
        .entry(list_id) // Key should be the LHS non-terminal
        .or_default()
        .push(Rule {
            lhs: list_id,
            rhs: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(1),
            fields: vec![],
        });

    grammar.set_start_symbol(list_id);
    grammar
}

#[test]
fn test_epsilon_with_recursion() {
    let grammar = list_grammar();
    // Test parsing
    let tree = parse_with_grammar(&grammar, "");
    assert!(tree.is_some(), "Failed to parse empty list");

    let tree = parse_with_grammar(&grammar, "a");
    assert!(tree.is_some(), "Failed to parse single element list");

    let tree = parse_with_grammar(&grammar, "aaa");
    assert!(tree.is_some(), "Failed to parse multi-element list");
}

#[test]
fn eof_cannot_borrow_an_empty_reduction_from_a_different_column() {
    use adze_glr_core::Action;
    use adze_ir::RuleId;

    let mut grammar = create_epsilon_grammar();
    // S → Optional, Optional → a | ε
    grammar.rules.get_mut(&SymbolId(10)).unwrap()[0]
        .rhs
        .truncate(1);
    assert!(parse_with_grammar(&grammar, "").is_some());
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &first_follow).unwrap();
    let eof = table.symbol_to_index[&table.eof_symbol];
    let other = table.symbol_to_index[&SymbolId(1)];
    let mut epsilon = std::mem::take(&mut table.action_table[0][eof]);
    assert_eq!(epsilon, [Action::Reduce(RuleId(2))]);
    table.action_table[0][other].append(&mut epsilon);
    let mut parser = GLRParser::new(table, grammar);
    parser.process_eof(0);
    assert!(parser.finish().is_err());
}

#[test]
fn eof_closes_a_long_right_recursive_list() {
    // Unlike List → List a, List → a List must reduce once per item on
    // the same EOF lookahead. Each reduction makes strict progress.
    let mut grammar = list_grammar();
    grammar.rules.get_mut(&SymbolId(10)).unwrap()[0]
        .rhs
        .reverse();
    for len in [0, 1, 62, 63, 64, 257] {
        let root = parse_with_grammar(&grammar, &"a".repeat(len))
            .unwrap_or_else(|| panic!("failed to close list of length {len}"));
        let mut list = root.as_ref();
        for offset in 0..len {
            assert_eq!(list.node.symbol_id, SymbolId(10));
            assert_eq!(list.node.byte_range, offset..len);
            let [item, tail] = list.children.as_slice() else {
                panic!("expected an item and the remaining list");
            };
            assert_eq!(item.subtree.node.symbol_id, SymbolId(1));
            assert_eq!(item.subtree.node.byte_range, offset..offset + 1);
            list = &tail.subtree;
        }
        assert_eq!(list.node.symbol_id, SymbolId(10));
        assert_eq!(list.node.byte_range, len..len);
        assert!(list.children.is_empty());
    }
}

#[test]
fn eof_closes_long_acyclic_unary_chains() {
    // Each production has one child. A fixed reduction budget must not
    // truncate a chain that advances to a different state on every step.
    let mut grammar = list_grammar();
    grammar.rules.clear();
    for i in 10..106 {
        let lhs = SymbolId(i);
        let child = if i == 105 {
            Symbol::Terminal(SymbolId(1))
        } else {
            Symbol::NonTerminal(SymbolId(i + 1))
        };
        grammar.rule_names.insert(lhs, format!("Layer{i}"));
        grammar.rules.insert(
            lhs,
            vec![Rule {
                lhs,
                rhs: vec![child],
                precedence: None,
                associativity: None,
                production_id: ProductionId(i - 10),
                fields: vec![],
            }],
        );
    }
    let root = parse_with_grammar(&grammar, "a").expect("96 unary productions");
    let mut node = root.as_ref();
    for id in 10..106 {
        assert_eq!(node.node.symbol_id, SymbolId(id));
        assert_eq!(node.node.byte_range, 0..1);
        assert_eq!(node.children.len(), 1);
        node = &node.children[0].subtree;
    }
    assert_eq!(node.node.symbol_id, SymbolId(1));
    assert!(node.children.is_empty());
}

#[test]
fn shared_nullable_suffix_closes_each_distinct_prefix() {
    use adze_ir::builder::GrammarBuilder;

    // The two reductions of 'a' have different prefixes, then move to the
    // same state on 'b'. Both need the same Opt -> ε action at the same byte.
    let grammar = GrammarBuilder::new("shared_suffix")
        .token("a", "a")
        .token("b", "b")
        .rule("Root", vec!["Left", "Tail"])
        .rule("Root", vec!["Right", "Tail"])
        .rule("Left", vec!["a"])
        .rule("Right", vec!["a"])
        .rule("Tail", vec!["b", "Opt"])
        .rule("Opt", vec![])
        .start("Root")
        .build();
    let ff = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let mut parser = GLRParser::new(table, grammar.clone());
    let mut lexer = GLRLexer::new(&grammar, "ab".to_owned()).unwrap();
    for token in lexer.tokenize_all() {
        parser.process_token(token.symbol_id, &token.text, token.byte_offset);
    }
    parser.process_eof(2);
    let roots = parser.finish_all_alternatives().unwrap();
    let mut names = Vec::new();
    for root in roots {
        assert_eq!(root.node.byte_range, 0..2);
        let [prefix, tail] = root.children.as_slice() else {
            panic!("expected prefix and Tail")
        };
        names.push(grammar.rule_names[&prefix.subtree.node.symbol_id].as_str());
        assert_eq!(prefix.subtree.node.byte_range, 0..1);
        let [b, opt] = tail.subtree.children.as_slice() else {
            panic!("expected b and Opt")
        };
        assert_eq!(b.subtree.node.byte_range, 1..2);
        assert_eq!(opt.subtree.node.byte_range, 2..2);
        assert!(opt.subtree.children.is_empty());
    }
    names.sort_unstable();
    assert_eq!(names, ["Left", "Right"]);
}

#[test]
fn unary_self_cycle_cannot_accept_or_hang() {
    use adze_glr_core::Action;
    use adze_ir::RuleId;
    let mut grammar = list_grammar();
    let rules = grammar.rules.get_mut(&SymbolId(10)).unwrap();
    rules.remove(1);
    rules[0].rhs.remove(0); // List -> a
    let ff = FirstFollowSets::compute(&grammar).unwrap();
    let mut table = build_lr1_automaton(&grammar, &ff).unwrap();
    let end = table.goto(table.initial_state, SymbolId(10)).unwrap();
    let eof = table.symbol_to_index[&table.eof_symbol];
    table.action_table[usize::from(end.0)][eof] = vec![Action::Reduce(RuleId(0))];
    let mut parser = GLRParser::new(table, grammar);
    parser.process_token(SymbolId(1), "a", 0);
    parser.process_eof(1);
    assert!(parser.finish().is_err());
}

#[test]
fn distinct_empty_slots_do_not_share_a_reduction_budget() {
    use adze_ir::builder::GrammarBuilder;

    let grammar = GrammarBuilder::new("empty_slots")
        .rule("Root", vec!["Empty"; 96])
        .rule("Empty", vec![])
        .start("Root")
        .build();
    let root = parse_with_grammar(&grammar, "").expect("all empty slots");
    assert_eq!(root.children.len(), 96);
    for child in &root.children {
        assert_eq!(grammar.rule_names[&child.subtree.node.symbol_id], "Empty");
        assert_eq!(child.subtree.node.byte_range, 0..0);
    }
}
