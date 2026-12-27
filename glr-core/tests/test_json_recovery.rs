//! Recovery and forest accounting for a JSON subset with sparse symbol IDs.
#![cfg(any(feature = "test_helpers", feature = "test-api"))]

#[path = "support/trees.rs"]
mod trees;
use trees::{Tree, trees};

use adze_glr_core::{Driver, FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};

fn create_json_grammar() -> Grammar {
    let mut grammar = Grammar::new("json".to_string());

    // Tokens
    let lbrace_id = SymbolId(1); // {
    let rbrace_id = SymbolId(2); // }
    let lbracket_id = SymbolId(3); // [
    let rbracket_id = SymbolId(4); // ]
    let comma_id = SymbolId(5); // ,
    let colon_id = SymbolId(6); // :
    let string_id = SymbolId(7); // "..."
    let number_id = SymbolId(8); // 123
    let true_id = SymbolId(9); // true
    let false_id = SymbolId(10); // false
    let null_id = SymbolId(11); // null

    // Non-terminals
    let value_id = SymbolId(20);
    let object_id = SymbolId(21);
    let array_id = SymbolId(22);
    let members_id = SymbolId(23);
    let member_id = SymbolId(24);
    let elements_id = SymbolId(25);

    // Define tokens
    grammar.tokens.insert(
        lbrace_id,
        Token {
            name: "lbrace".to_string(),
            pattern: TokenPattern::String("{".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        rbrace_id,
        Token {
            name: "rbrace".to_string(),
            pattern: TokenPattern::String("}".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        lbracket_id,
        Token {
            name: "lbracket".to_string(),
            pattern: TokenPattern::String("[".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        rbracket_id,
        Token {
            name: "rbracket".to_string(),
            pattern: TokenPattern::String("]".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        comma_id,
        Token {
            name: "comma".to_string(),
            pattern: TokenPattern::String(",".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        colon_id,
        Token {
            name: "colon".to_string(),
            pattern: TokenPattern::String(":".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        string_id,
        Token {
            name: "string".to_string(),
            pattern: TokenPattern::Regex(r#""[^"]*""#.to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        number_id,
        Token {
            name: "number".to_string(),
            pattern: TokenPattern::Regex(r"\d+(\.\d+)?".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        true_id,
        Token {
            name: "true".to_string(),
            pattern: TokenPattern::String("true".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        false_id,
        Token {
            name: "false".to_string(),
            pattern: TokenPattern::String("false".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        null_id,
        Token {
            name: "null".to_string(),
            pattern: TokenPattern::String("null".to_string()),
            fragile: false,
        },
    );

    // Define non-terminals
    grammar.rule_names.insert(value_id, "value".to_string());
    grammar.rule_names.insert(object_id, "object".to_string());
    grammar.rule_names.insert(array_id, "array".to_string());
    grammar.rule_names.insert(members_id, "members".to_string());
    grammar.rule_names.insert(member_id, "member".to_string());
    grammar
        .rule_names
        .insert(elements_id, "elements".to_string());

    grammar.set_start_symbol(value_id);

    // Rules
    // value → object | array | string | number
    grammar.add_rule(Rule {
        lhs: value_id,
        rhs: vec![Symbol::NonTerminal(object_id)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(0),
        fields: vec![],
    });

    grammar.add_rule(Rule {
        lhs: value_id,
        rhs: vec![Symbol::NonTerminal(array_id)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(1),
        fields: vec![],
    });

    grammar.add_rule(Rule {
        lhs: value_id,
        rhs: vec![Symbol::Terminal(string_id)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(2),
        fields: vec![],
    });

    grammar.add_rule(Rule {
        lhs: value_id,
        rhs: vec![Symbol::Terminal(number_id)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(3),
        fields: vec![],
    });

    // object → { } | { members }
    grammar.add_rule(Rule {
        lhs: object_id,
        rhs: vec![Symbol::Terminal(lbrace_id), Symbol::Terminal(rbrace_id)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(4),
        fields: vec![],
    });

    grammar.add_rule(Rule {
        lhs: object_id,
        rhs: vec![
            Symbol::Terminal(lbrace_id),
            Symbol::NonTerminal(members_id),
            Symbol::Terminal(rbrace_id),
        ],
        precedence: None,
        associativity: None,
        production_id: ProductionId(5),
        fields: vec![],
    });

    // array → [ ] | [ elements ]
    grammar.add_rule(Rule {
        lhs: array_id,
        rhs: vec![Symbol::Terminal(lbracket_id), Symbol::Terminal(rbracket_id)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(6),
        fields: vec![],
    });

    grammar.add_rule(Rule {
        lhs: array_id,
        rhs: vec![
            Symbol::Terminal(lbracket_id),
            Symbol::NonTerminal(elements_id),
            Symbol::Terminal(rbracket_id),
        ],
        precedence: None,
        associativity: None,
        production_id: ProductionId(7),
        fields: vec![],
    });

    // member → string : value
    grammar.add_rule(Rule {
        lhs: member_id,
        rhs: vec![
            Symbol::Terminal(string_id),
            Symbol::Terminal(colon_id),
            Symbol::NonTerminal(value_id),
        ],
        precedence: None,
        associativity: None,
        production_id: ProductionId(8),
        fields: vec![],
    });

    // members → member | member , members
    grammar.add_rule(Rule {
        lhs: members_id,
        rhs: vec![Symbol::NonTerminal(member_id)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(9),
        fields: vec![],
    });

    grammar.add_rule(Rule {
        lhs: members_id,
        rhs: vec![
            Symbol::NonTerminal(member_id),
            Symbol::Terminal(comma_id),
            Symbol::NonTerminal(members_id),
        ],
        precedence: None,
        associativity: None,
        production_id: ProductionId(10),
        fields: vec![],
    });

    // elements → value | value , elements
    grammar.add_rule(Rule {
        lhs: elements_id,
        rhs: vec![Symbol::NonTerminal(value_id)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(11),
        fields: vec![],
    });

    grammar.add_rule(Rule {
        lhs: elements_id,
        rhs: vec![
            Symbol::NonTerminal(value_id),
            Symbol::Terminal(comma_id),
            Symbol::NonTerminal(elements_id),
        ],
        precedence: None,
        associativity: None,
        production_id: ProductionId(12),
        fields: vec![],
    });

    grammar
}

fn json_table() -> adze_glr_core::ParseTable {
    let grammar = create_json_grammar();
    let first_follow = FirstFollowSets::compute(&grammar).expect("JSON first/follow");
    build_lr1_automaton(&grammar, &first_follow).expect("JSON LR table")
}

fn leaves(forest: &adze_glr_core::Forest, tree: &Tree<'_>) -> Vec<(u32, u32, u32, bool)> {
    let view = forest.view();
    let mut pending = vec![tree.root];
    let mut result = Vec::new();
    while let Some(id) = pending.pop() {
        let children = tree.children(id);
        if children.is_empty() {
            let span = view.span(id);
            let meta = view.error_meta(id);
            assert!(!meta.is_error);
            assert_eq!(meta.cost, u32::from(meta.missing));
            result.push((view.kind(id), span.start, span.end, meta.missing));
        } else {
            pending.extend(children.iter().rev().copied());
        }
    }
    result
}

#[test]
fn test_valid_json_clean_forest() {
    let table = json_table();
    let eof = u32::from(table.eof_symbol.0);
    let forest = Driver::new(&table)
        .parse_tokens([(1, 0, 1), (2, 1, 2), (eof, 2, 2)])
        .expect("complete empty object");
    let [tree] = &trees(&forest)[..] else {
        panic!("expected one JSON value");
    };
    assert_eq!(
        forest.view().kind(tree.root),
        u32::from(table.start_symbol.0)
    );
    assert_eq!(leaves(&forest, tree), [(1, 0, 1, false), (2, 1, 2, false)]);
    assert_eq!(forest.debug_error_stats(), (false, 0, 0));
}

#[test]
fn test_missing_closing_brace_recovery() {
    use adze_glr_core::{LexMode, ts_lexer::NextToken};
    type NoScanner = fn(&str, usize, &[bool], LexMode) -> Option<NextToken>;

    let table = json_table();
    let eof = u32::from(table.eof_symbol.0);
    let explicit = Driver::new(&table)
        .parse_tokens([(1, 0, 1), (eof, 1, 1)])
        .expect("insert a closing brace at EOF");
    let streaming = Driver::new(&table)
        .parse_streaming(
            "{",
            |_, _, _| {
                Some(NextToken {
                    kind: 1,
                    start: 0,
                    end: 1,
                })
            },
            None::<NoScanner>,
        )
        .expect("insert a closing brace at physical EOF");
    for forest in [explicit, streaming] {
        let [tree] = &trees(&forest)[..] else {
            panic!("expected exactly one recovered object");
        };
        assert_eq!(leaves(&forest, tree), [(1, 0, 1, false), (2, 1, 1, true)]);
        // Inserting a key was also possible, but that branch never accepted.
        assert_eq!(forest.debug_error_stats(), (false, 1, 1));
    }
}

#[test]
fn test_trailing_comma_recovery() {
    let table = json_table();
    let eof = u32::from(table.eof_symbol.0);
    // [1,] can be repaired by inserting a string or a number before the
    // real closing bracket. Keep both parses and charge only their repairs.
    let forest = Driver::new(&table)
        .parse_tokens([(3, 0, 1), (8, 1, 2), (5, 2, 3), (4, 3, 4), (eof, 4, 4)])
        .expect("recover a missing array value");
    let mut inserted = Vec::new();
    for tree in trees(&forest) {
        let tokens = leaves(&forest, &tree);
        let [open, number, comma, missing, close] = tokens.as_slice() else {
            panic!("expected five leaves, got {tokens:?}");
        };
        assert_eq!(*open, (3, 0, 1, false));
        assert_eq!(*number, (8, 1, 2, false));
        assert_eq!(*comma, (5, 2, 3, false));
        assert_eq!(*missing, (missing.0, 3, 3, true));
        assert_eq!(*close, (4, 3, 4, false));
        inserted.push(missing.0);
    }
    inserted.sort_unstable();
    assert_eq!(inserted, [7, 8]);
    assert_eq!(forest.debug_error_stats(), (false, 2, 2));
}

#[test]
fn test_eof_not_zero() {
    let table = json_table();
    assert_ne!(table.eof_symbol, SymbolId(0));
    assert!(usize::from(table.eof_symbol.0) >= table.token_count + table.external_token_count);
    assert!(table.symbol_to_index.contains_key(&table.eof_symbol));
}
