//! Resolve conflicts from step precedence, then merge equivalent states.
use adze_glr_core::{
    Action, FirstFollowSets, Level, ParseTable, ProductionPrecedence, RankedEntry, StepPrecedences,
    build_lr1_automaton, build_lr1_automaton_with_steps,
};
use adze_ir::{
    Associativity, Grammar, ProductionId, Rule, StateId, Symbol, SymbolId, Token, TokenPattern,
};
use std::collections::BTreeSet;

const N: SymbolId = SymbolId(1);
const PLUS: SymbolId = SymbolId(2);
const STAR: SymbolId = SymbolId(3);
const OPEN: SymbolId = SymbolId(4);
const CLOSE: SymbolId = SymbolId(5);
const START: SymbolId = SymbolId(10);
const EXPR: SymbolId = SymbolId(11);

/// `start -> expr`, `expr -> n | expr + expr | expr * expr | ( expr )`.
fn grammar() -> Grammar {
    let mut grammar = Grammar::new("steps".into());
    for (id, text) in [
        (N, "n"),
        (PLUS, "+"),
        (STAR, "*"),
        (OPEN, "("),
        (CLOSE, ")"),
    ] {
        grammar.tokens.insert(
            id,
            Token {
                name: text.into(),
                pattern: TokenPattern::String(text.into()),
                fragile: false,
            },
        );
    }
    let expr = Symbol::NonTerminal(EXPR);
    let sides = |operator| vec![expr.clone(), Symbol::Terminal(operator), expr.clone()];
    for (production, (lhs, rhs)) in [
        (START, vec![expr.clone()]),
        (EXPR, vec![Symbol::Terminal(N)]),
        (EXPR, sides(PLUS)),
        (EXPR, sides(STAR)),
        (
            EXPR,
            vec![
                Symbol::Terminal(OPEN),
                expr.clone(),
                Symbol::Terminal(CLOSE),
            ],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        grammar.add_rule(Rule {
            lhs,
            rhs,
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(production as u16),
        });
    }
    grammar.rule_names.insert(START, "start".into());
    grammar.rule_names.insert(EXPR, "expr".into());
    grammar.set_start_symbol(START);
    grammar
}

fn steps(
    plus: (Level, Option<Associativity>),
    star: (Level, Option<Associativity>),
    orderings: Vec<Vec<RankedEntry>>,
) -> StepPrecedences {
    let production = |step| ProductionPrecedence {
        steps: vec![step; 3],
        dynamic: 0,
    };
    StepPrecedences {
        productions: [
            (ProductionId(2), production(plus)),
            (ProductionId(3), production(star)),
        ]
        .into(),
        orderings,
        structured_extras: Vec::new(),
    }
}

fn build(steps: &StepPrecedences, interference: &BTreeSet<(SymbolId, SymbolId)>) -> ParseTable {
    let grammar = grammar();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    build_lr1_automaton_with_steps(&grammar, &sets, steps, interference).unwrap()
}

/// Operators and the parse of `text`, with each operation in parentheses.
fn parse(table: &ParseTable, text: &str) -> String {
    let mut states = vec![table.initial_state];
    let mut values: Vec<String> = Vec::new();
    let mut input = text.chars().peekable();
    loop {
        let symbol = match input.peek() {
            Some('n') => N,
            Some('+') => PLUS,
            Some('*') => STAR,
            Some('(') => OPEN,
            Some(')') => CLOSE,
            _ => table.eof_symbol,
        };
        let actions = table.actions(*states.last().unwrap(), symbol);
        assert_eq!(actions.len(), 1, "{text}: {actions:?}");
        match &actions[0] {
            Action::Shift(to) => {
                states.push(*to);
                values.push(input.next().unwrap().to_string());
            }
            Action::Reduce(rule) => {
                let rule = &table.rules[usize::from(rule.0)];
                let at = values.len() - usize::from(rule.rhs_len);
                let children = values.split_off(at);
                states.truncate(at + 1);
                states.push(table.goto(*states.last().unwrap(), rule.lhs).unwrap());
                values.push(match children.as_slice() {
                    [one] => one.clone(),
                    many => format!("[{}]", many.concat()),
                });
            }
            Action::Accept => return values.concat(),
            other => panic!("{text}: {other:?}"),
        }
    }
}

const LEFT: Option<Associativity> = Some(Associativity::Left);
const RIGHT: Option<Associativity> = Some(Associativity::Right);

#[test]
fn numbers_and_sides_decide() {
    let none = BTreeSet::new();
    let table = build(
        &steps((Level::Number(1), LEFT), (Level::Number(2), LEFT), vec![]),
        &none,
    );
    assert_eq!(parse(&table, "n+n*n+n"), "[[n+[n*n]]+n]");
    let table = build(
        &steps((Level::Number(2), RIGHT), (Level::Number(1), RIGHT), vec![]),
        &none,
    );
    assert_eq!(parse(&table, "n+n+n*n"), "[[n+[n+n]]*n]");
}

#[test]
fn a_list_orders_names_and_rules() {
    let list = |entries: &[RankedEntry]| vec![entries.to_vec()];
    let table = build(
        &steps(
            (Level::Named(0), LEFT),
            (Level::Named(1), LEFT),
            list(&[RankedEntry::Named(1), RankedEntry::Named(0)]),
        ),
        &BTreeSet::new(),
    );
    assert_eq!(parse(&table, "n*n+n*n"), "[[n*n]+[n*n]]");
    // `*` outranks the rule, and the rule outranks `+`.
    let table = build(
        &steps(
            (Level::Named(0), None),
            (Level::Unranked, LEFT),
            list(&[RankedEntry::Rule(EXPR), RankedEntry::Named(0)]),
        ),
        &BTreeSet::new(),
    );
    assert_eq!(parse(&table, "n+n*n"), "[n+[n*n]]");
}

#[test]
fn unranked_conflicts_stay_for_the_driver() {
    let table = build(&StepPrecedences::default(), &BTreeSet::new());
    let widest = table
        .action_table
        .iter()
        .flatten()
        .map(|cell| cell.len())
        .max();
    assert_eq!(widest, Some(2));
}

#[test]
fn merging_keeps_the_language_and_respects_the_lexer() {
    let ranked = steps((Level::Number(1), LEFT), (Level::Number(2), LEFT), vec![]);
    let grammar = grammar();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let canonical = build_lr1_automaton(&grammar, &sets).unwrap();
    let merged = build(&ranked, &BTreeSet::new());
    assert!(
        merged.state_count < canonical.state_count,
        "{} of {}",
        merged.state_count,
        canonical.state_count
    );
    assert_eq!(parse(&merged, "((n+n)*n)*(n)"), "[[([[([n+n])]*n])]*[(n)]]");

    // If `)` can take input from another token, no state may gain it.
    let blocked: BTreeSet<_> = [N, PLUS, STAR, OPEN].map(|present| (CLOSE, present)).into();
    let separate = build(&ranked, &blocked);
    assert!(separate.state_count > merged.state_count);
    assert_eq!(parse(&separate, "(n+n)*n"), parse(&merged, "(n+n)*n"));
}

/// An extra with parts has states of its own in the same table. Its opening
/// token leads there from the initial state, and loops everywhere else.
#[test]
fn an_extra_with_parts_is_parsed_from_its_own_state() {
    const NOTE: SymbolId = SymbolId(20);
    const HASH: SymbolId = SymbolId(21);
    const OPENING: SymbolId = SymbolId(22);
    let mut grammar = grammar();
    for id in [HASH, OPENING] {
        grammar.tokens.insert(
            id,
            Token {
                name: format!("hash_{}", id.0),
                pattern: TokenPattern::String("#".into()),
                fragile: false,
            },
        );
    }
    grammar.rule_names.insert(NOTE, "note".into());
    grammar.add_rule(Rule {
        lhs: NOTE,
        rhs: vec![Symbol::Terminal(HASH), Symbol::Terminal(N)],
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(40),
    });
    grammar.extras.push(OPENING);
    let mut steps = steps((Level::Number(1), LEFT), (Level::Number(2), LEFT), vec![]);
    steps.structured_extras.push((OPENING, NOTE));
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let table = build_lr1_automaton_with_steps(&grammar, &sets, &steps, &BTreeSet::new()).unwrap();

    assert_eq!(parse(&table, "n+n*n"), "[n+[n*n]]");
    assert_eq!(table.structured_extra(HASH), None);
    let start = table.structured_extra(OPENING).unwrap();
    for state in (1..table.state_count as u16).map(StateId) {
        assert_eq!(table.actions(state, OPENING), [Action::Shift(state)]);
    }
    let shift = |state, symbol| match table.actions(state, symbol) {
        [Action::Shift(to)] => *to,
        other => panic!("{other:?}"),
    };
    let end = shift(shift(start, HASH), N);
    // Nothing that follows the extra decides how it ends.
    let ends = |symbol: &SymbolId| !table.actions(end, *symbol).is_empty();
    let lookaheads = table.symbol_to_index.keys().copied().filter(ends);
    assert_eq!(
        lookaheads.collect::<BTreeSet<_>>(),
        [table.eof_symbol, OPENING].into()
    );
    assert!(matches!(
        table.actions(end, table.eof_symbol),
        [Action::Reduce(_)]
    ));
}
