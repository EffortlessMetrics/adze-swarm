//! States merged with the lexical facts of a real grammar must keep every
//! parse. A limit of zero makes these small tables oversized.

use adze_glr_core::ts_lexer::NextToken;
use adze_glr_core::{
    Action, Driver, FirstFollowSets, ForestView, LexMode, ParseTable, build_lr1_automaton,
    build_lr1_automaton_within,
};
use adze_ir::builder::GrammarBuilder;
use adze_ir::{Grammar, StateId, SymbolId, TokenPattern};
use adze_tablegen::lexer_gen::lexical_interference;

/// The canonical table and the merged one.
fn tables(grammar: &mut Grammar) -> (ParseTable, ParseTable) {
    grammar.normalize();
    let sets = FirstFollowSets::compute(grammar).unwrap();
    let canonical = build_lr1_automaton(grammar, &sets).unwrap();
    let merged =
        build_lr1_automaton_within(grammar, &sets, 0, || lexical_interference(grammar)).unwrap();
    (canonical, merged)
}

/// Whether `text` parses without a repair. Each mode returns the longest token
/// that its states accept, as a generated lexer does.
fn accepts(grammar: &Grammar, table: &ParseTable, text: &str) -> bool {
    let lexer = |input: &str, at: usize, mode: LexMode| {
        let rest = &input[at..];
        let mut best: Option<(usize, usize, SymbolId)> = None;
        for (&symbol, token) in &grammar.tokens {
            let accepted = (0..table.state_count).any(|state| {
                let state = StateId(state as u16);
                table.lex_mode(state) == mode && !table.actions(state, symbol).is_empty()
            });
            let len = match &token.pattern {
                TokenPattern::String(text) if rest.starts_with(text) => text.len(),
                // The generated identifier matcher also admits `_` first.
                TokenPattern::Regex(_) => rest
                    .find(|c: char| c != '_' && !c.is_alphanumeric())
                    .unwrap_or(rest.len()),
                TokenPattern::String(_) => 0,
            };
            let column = table.symbol_to_index[&symbol];
            let better = best
                .is_none_or(|(known, order, _)| len > known || (len == known && column < order));
            if accepted && len > 0 && better {
                best = Some((len, column, symbol));
            }
        }
        best.map(|(len, _, symbol)| NextToken {
            kind: symbol.0.into(),
            start: at as u32,
            end: (at + len) as u32,
        })
    };
    // The driver repairs small errors, so success alone proves little.
    fn clean(view: &dyn ForestView, node: u32) -> bool {
        let meta = view.error_meta(node);
        !meta.missing
            && !meta.is_error
            && meta.cost == 0
            && view.best_children(node).iter().all(|&id| clean(view, id))
    }
    Driver::new(table)
        .parse_streaming(text, lexer, None::<fn(&str, usize, &[bool], _) -> _>)
        .is_ok_and(|forest| {
            let view = forest.view();
            !view.roots().is_empty() && view.roots().iter().all(|&root| clean(view, root))
        })
}

#[test]
fn a_unicode_identifier_does_not_take_an_underscore_token() {
    let mut grammar = GrammarBuilder::new("underscore")
        .token("p", "p")
        .token("q", "q")
        .token("n", "n")
        .token("_", "_")
        .token("x", "x")
        .token("!", "!")
        .token("?", "?")
        .token("id", r"\p{XID_Start}\p{XID_Continue}*")
        .rule("s", vec!["p", "first", "_", "x"])
        .rule("s", vec!["p", "second", "!"])
        .rule("s", vec!["q", "first", "?"])
        .rule("s", vec!["q", "second", "id"])
        .rule("first", vec!["n"])
        .rule("second", vec!["n"])
        .start("s")
        .build();
    let (canonical, merged) = tables(&mut grammar);
    for input in ["pn_x", "pn!", "qn?", "qnword"] {
        assert!(accepts(&grammar, &canonical, input), "canonical {input}");
        assert!(accepts(&grammar, &merged, input), "merged {input}");
    }
}

#[test]
fn a_state_does_not_take_text_that_another_active_stack_needs() {
    let mut grammar = GrammarBuilder::new("stacks")
        .token("p", "p")
        .token("q", "q")
        .token("n", "n")
        .token("a", "a")
        .token("b", "b")
        .token("c", "c")
        .token("bc", "bc")
        .rule("s", vec!["u", "first", "a"])
        .rule("s", vec!["q", "first", "bc"])
        .rule("s", vec!["v", "second", "b", "c"])
        .rule("u", vec!["p"])
        .rule("v", vec!["p"])
        .rule("first", vec!["n"])
        .rule("second", vec!["n"])
        .start("s")
        .build();
    let (canonical, merged) = tables(&mut grammar);
    for input in ["pna", "qnbc", "pnbc"] {
        assert!(accepts(&grammar, &canonical, input), "canonical {input}");
        assert!(accepts(&grammar, &merged, input), "merged {input}");
    }
}

/// The reductions of a deterministic parse, or the position of the refused
/// token.
fn run(table: &ParseTable, input: &[SymbolId]) -> Result<Vec<u16>, usize> {
    let mut stack = vec![table.initial_state];
    let mut position = 0;
    let mut reductions = Vec::new();
    loop {
        let symbol = input.get(position).copied().unwrap_or(table.eof_symbol);
        match table.actions(*stack.last().unwrap(), symbol) {
            [Action::Shift(next)] => {
                stack.push(*next);
                position += 1;
            }
            [Action::Reduce(rule)] => {
                let production = &table.rules[usize::from(rule.0)];
                stack.truncate(stack.len() - usize::from(production.rhs_len));
                stack.push(table.goto(*stack.last().unwrap(), production.lhs).unwrap());
                reductions.push(rule.0);
            }
            [Action::Accept] => return Ok(reductions),
            [] => return Err(position),
            other => panic!("conflicting cell {other:?}"),
        }
    }
}

#[test]
fn gotos_indexed_by_symbol_survive_merging() {
    // The start symbol is declared first, so its direct column is also the
    // number of a terminal column.
    let mut grammar = GrammarBuilder::new("contexts")
        .rule("s", vec!["p", "sum", ")"])
        .rule("s", vec!["q", "sum", "]"])
        .rule("sum", vec!["sum", "+", "n"])
        .rule("sum", vec!["n"])
        .token("p", "<")
        .token("q", ">")
        .token("n", "[0-9]+")
        .token("+", "+")
        .token(")", ")")
        .token("]", "]")
        .start("s")
        .build();
    let (canonical, merged) = tables(&mut grammar);
    assert!(merged.state_count < canonical.state_count);
    let merged = merged.remap_goto_to_direct_symbol_id();
    let start = grammar.start_symbol().unwrap();
    assert!(usize::from(start.0) < merged.terminal_boundary());

    let tokens: Vec<_> = grammar.tokens.keys().copied().collect();
    let mut accepted = 0;
    for length in 0..=4 {
        for mut code in 0..tokens.len().pow(length) {
            let input: Vec<_> = (0..length)
                .map(|_| {
                    let token = tokens[code % tokens.len()];
                    code /= tokens.len();
                    token
                })
                .collect();
            let expected = run(&canonical, &input);
            assert_eq!(run(&merged, &input), expected, "{input:?}");
            accepted += usize::from(expected.is_ok());
        }
    }
    assert_eq!(accepted, 2);
}
