//! State numbers only have to fit a table after its states were merged (#876).
use adze_glr_core::{
    Action, FirstFollowSets, GLRError, LexicalInterference, ParseTable, StepPrecedences,
    build_lr1_automaton, build_lr1_automaton_with_steps,
};
use adze_ir::{Grammar, StateId, SymbolId, builder::GrammarBuilder};

const CONTEXTS: usize = 280;
const LENGTH: usize = 240;

/// `s = open_0 m close_0 | open_1 m close_1 | ...`, where `m` is a long run
/// of `x`. A canonical automaton repeats every state of `m` in each context.
fn grammar() -> Grammar {
    let brackets: Vec<_> = (0..CONTEXTS)
        .map(|context| (format!("open_{context}"), format!("close_{context}")))
        .collect();
    let mut builder = GrammarBuilder::new("contexts").token("x", "x");
    for (open, close) in &brackets {
        builder = builder.token(open, open).token(close, close);
    }
    for (open, close) in &brackets {
        builder = builder.rule("s", vec![open, "m", close]);
    }
    builder.rule("m", vec!["x"; LENGTH]).start("s").build()
}

fn token(grammar: &Grammar, name: &str) -> SymbolId {
    let mut tokens = grammar.tokens.iter();
    *tokens.find(|(_, token)| token.name == name).unwrap().0
}

fn accepts(table: &ParseTable, input: impl IntoIterator<Item = SymbolId>) -> bool {
    let mut stack = vec![StateId(0)];
    for token in input.into_iter().chain([table.eof_symbol]) {
        loop {
            let state = *stack.last().unwrap();
            match table.actions(state, token) {
                [] => return false,
                [Action::Shift(to)] => {
                    stack.push(*to);
                    break;
                }
                [Action::Reduce(rule)] => {
                    let rule = &table.rules[usize::from(rule.0)];
                    stack.truncate(stack.len() - usize::from(rule.rhs_len));
                    let below = *stack.last().unwrap();
                    stack.push(table.goto(below, rule.lhs).unwrap());
                }
                [Action::Accept] => return true,
                other => panic!("unexpected actions {other:?}"),
            }
        }
    }
    panic!("the end of input neither accepts nor fails")
}

#[test]
fn states_beyond_the_limit_are_merged_first() {
    let grammar = grammar();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    assert!(matches!(
        build_lr1_automaton(&grammar, &sets),
        Err(GLRError::StateMachine(message)) if message.contains("State ID overflow")
    ));

    let steps = StepPrecedences::default();
    let table =
        build_lr1_automaton_with_steps(&grammar, &sets, &steps, &LexicalInterference::new())
            .unwrap();
    // The start, the end, the run, two states around it per context, and one
    // that every closing token leads to.
    assert_eq!(table.state_count, 2 + LENGTH + 2 * CONTEXTS + 1);
    let input = |open: usize, run: usize, close: usize| {
        let open = token(&grammar, &format!("open_{open}"));
        let close = token(&grammar, &format!("close_{close}"));
        let run = std::iter::repeat_n(token(&grammar, "x"), run);
        std::iter::once(open).chain(run).chain([close])
    };
    for context in [0, 1, CONTEXTS - 1] {
        assert!(accepts(&table, input(context, LENGTH, context)));
        assert!(!accepts(&table, input(context, LENGTH, 2)));
        assert!(!accepts(&table, input(context, LENGTH - 1, context)));
    }
}

#[test]
fn too_many_states_after_merging_are_reported() {
    let grammar = grammar();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    // No state that accepts one closing token may gain another.
    let closing: Vec<_> = (0..CONTEXTS)
        .map(|context| token(&grammar, &format!("close_{context}")))
        .collect();
    let interference: LexicalInterference = closing
        .iter()
        .flat_map(|added| closing.iter().map(move |present| (*added, *present)))
        .filter(|(added, present)| added != present)
        .collect();
    let steps = StepPrecedences::default();
    let result = build_lr1_automaton_with_steps(&grammar, &sets, &steps, &interference);
    assert!(matches!(
        result,
        Err(GLRError::StateMachine(message)) if message.contains("remain after merging")
    ));
}
