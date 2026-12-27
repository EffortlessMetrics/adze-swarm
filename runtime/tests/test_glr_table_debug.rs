// Parse table generation for rules stored under helper symbols
use adze_glr_core::{Action, FirstFollowSets, build_lr1_automaton};
use adze_ir::{
    Associativity, Grammar, Precedence, PrecedenceKind, ProductionId, Rule, Symbol, SymbolId,
    Token, TokenPattern,
};

fn build_arithmetic_grammar() -> Grammar {
    let mut grammar = Grammar::new("arithmetic".to_string());

    // Tokens (start from 1, as 0 is reserved for EOF)
    grammar.tokens.insert(
        SymbolId(1),
        Token {
            name: "number".to_string(),
            pattern: TokenPattern::Regex(r"\d+".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        SymbolId(2),
        Token {
            name: "plus".to_string(),
            pattern: TokenPattern::String("+".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        SymbolId(3),
        Token {
            name: "minus".to_string(),
            pattern: TokenPattern::String("-".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        SymbolId(4),
        Token {
            name: "times".to_string(),
            pattern: TokenPattern::String("*".to_string()),
            fragile: false,
        },
    );

    grammar.tokens.insert(
        SymbolId(5),
        Token {
            name: "divide".to_string(),
            pattern: TokenPattern::String("/".to_string()),
            fragile: false,
        },
    );

    // Non-terminals
    let expr_id = SymbolId(10);
    grammar.rule_names.insert(expr_id, "expr".to_string());

    // Precedence declarations
    grammar.precedences.push(Precedence {
        level: 1,
        associativity: Associativity::Left,
        symbols: vec![SymbolId(2), SymbolId(3)], // + -
    });

    grammar.precedences.push(Precedence {
        level: 2,
        associativity: Associativity::Left,
        symbols: vec![SymbolId(4), SymbolId(5)], // * /
    });

    // Rules
    // expr -> number
    grammar.rules.entry(expr_id).or_default().push(Rule {
        lhs: expr_id,
        rhs: vec![Symbol::Terminal(SymbolId(1))],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(0),
    });

    // expr -> expr + expr
    grammar.rules.entry(SymbolId(11)).or_default().push(Rule {
        lhs: expr_id,
        rhs: vec![
            Symbol::NonTerminal(expr_id),
            Symbol::Terminal(SymbolId(2)),
            Symbol::NonTerminal(expr_id),
        ],
        precedence: Some(PrecedenceKind::Static(1)),
        associativity: Some(Associativity::Left),
        fields: vec![],
        production_id: ProductionId(1),
    });

    // expr -> expr - expr
    grammar.rules.entry(SymbolId(12)).or_default().push(Rule {
        lhs: expr_id,
        rhs: vec![
            Symbol::NonTerminal(expr_id),
            Symbol::Terminal(SymbolId(3)),
            Symbol::NonTerminal(expr_id),
        ],
        precedence: Some(PrecedenceKind::Static(1)),
        associativity: Some(Associativity::Left),
        fields: vec![],
        production_id: ProductionId(2),
    });

    // expr -> expr * expr
    grammar.rules.entry(SymbolId(13)).or_default().push(Rule {
        lhs: expr_id,
        rhs: vec![
            Symbol::NonTerminal(expr_id),
            Symbol::Terminal(SymbolId(4)),
            Symbol::NonTerminal(expr_id),
        ],
        precedence: Some(PrecedenceKind::Static(2)),
        associativity: Some(Associativity::Left),
        fields: vec![],
        production_id: ProductionId(3),
    });

    // expr -> expr / expr
    grammar.rules.entry(SymbolId(14)).or_default().push(Rule {
        lhs: expr_id,
        rhs: vec![
            Symbol::NonTerminal(expr_id),
            Symbol::Terminal(SymbolId(5)),
            Symbol::NonTerminal(expr_id),
        ],
        precedence: Some(PrecedenceKind::Static(2)),
        associativity: Some(Associativity::Left),
        fields: vec![],
        production_id: ProductionId(4),
    });

    grammar.set_start_symbol(expr_id);
    grammar
}

#[test]
fn shifted_number_reduces_on_every_operator_and_end_of_input() {
    // Symbol IDs run past the symbol count, which once overflowed a bit set.
    let grammar = build_arithmetic_grammar();
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &first_follow).unwrap();

    let actions = |state: usize, symbol: SymbolId| {
        let column = table.symbol_to_index[&symbol];
        table.action_table[state][column].as_slice()
    };
    let number = SymbolId(1);
    let [Action::Shift(after_number)] = actions(usize::from(table.initial_state.0), number) else {
        panic!("the initial state must shift a number");
    };
    let after_number = usize::from(after_number.0);
    for lookahead in [
        table.eof_symbol,
        SymbolId(2),
        SymbolId(3),
        SymbolId(4),
        SymbolId(5),
    ] {
        let [Action::Reduce(rule)] = actions(after_number, lookahead) else {
            panic!("a number must reduce before symbol {}", lookahead.0);
        };
        let rule = &table.rules[usize::from(rule.0)];
        assert_eq!((rule.lhs, rule.rhs_len), (SymbolId(10), 1));
    }
}
