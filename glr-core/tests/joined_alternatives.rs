//! Alternatives that differ only in what was already read share their
//! states (#876).
use adze_glr_core::ts_lexer::NextToken;
use adze_glr_core::{
    Action, Driver, FirstFollowSets, Level, LexMode, LexicalInterference, ParseTable,
    ProductionPrecedence, RankedEntry, StepPrecedences, build_contested_automaton,
    build_imported_automaton, build_lr1_automaton_with_steps,
};
use adze_ir::{
    AliasSequence, FieldId, Grammar, ProductionId, RuleId, Symbol, SymbolId,
    builder::GrammarBuilder,
};

/// `s = item`, `item = "a" "x" "y" | "b" "x" "y"`.
fn grammar() -> Grammar {
    let builder = GrammarBuilder::new("alternatives")
        .token("a", "a")
        .token("b", "b")
        .token("x", "x")
        .token("y", "y")
        .rule("s", vec!["item"])
        .rule("item", vec!["a", "x", "y"])
        .rule("item", vec!["b", "x", "y"])
        .start("s");
    numbered(builder.build())
}

/// Give every rule its own production, as the importer does.
fn numbered(mut grammar: Grammar) -> Grammar {
    for (id, rule) in (0..).zip(grammar.rules.values_mut().flatten()) {
        rule.production_id = ProductionId(id);
    }
    grammar
}

/// The production of the second alternative of `item`.
fn second(grammar: &Grammar) -> ProductionId {
    let mut rules = grammar.rules.values().filter(|rules| rules.len() == 2);
    rules.next().unwrap()[1].production_id
}

fn build(grammar: &Grammar, steps: &StepPrecedences) -> ParseTable {
    let sets = FirstFollowSets::compute(grammar).unwrap();
    build_lr1_automaton_with_steps(grammar, &sets, steps, &LexicalInterference::default()).unwrap()
}

fn states(grammar: &Grammar) -> usize {
    build(grammar, &StepPrecedences::default()).state_count
}

/// The tokens below `item`, or nothing if the parser had to repair the input.
fn children(grammar: &Grammar, table: &ParseTable, text: &str) -> Option<Vec<String>> {
    let lexer = |input: &str, at: usize, _: LexMode| {
        let mut tokens = grammar.tokens.iter();
        let (symbol, _) = tokens.find(|(_, token)| input[at..].starts_with(&token.name))?;
        Some(NextToken {
            kind: symbol.0.into(),
            start: at as u32,
            end: at as u32 + 1,
        })
    };
    let forest = Driver::new(table)
        .parse_streaming(text, lexer, None::<fn(&str, usize, &[bool], _) -> _>)
        .ok()?;
    let view = forest.view();
    let mut pending = view.roots().to_vec();
    let mut names = Vec::new();
    while let Some(node) = pending.pop() {
        let meta = view.error_meta(node);
        if meta.missing || meta.is_error {
            return None;
        }
        pending.extend(view.best_children(node).iter().rev());
        let token = grammar.tokens.get(&SymbolId(view.kind(node) as u16));
        names.extend(token.map(|token| token.name.clone()));
    }
    Some(names)
}

#[test]
fn alternatives_share_states_and_keep_their_own_children() {
    let grammar = grammar();
    let table = build(&grammar, &StepPrecedences::default());
    // The start, `s`, `item`, and one state each after `x`, `y` and either
    // of `a` and `b`.
    assert_eq!(table.state_count, 6);
    for text in ["axy", "bxy"] {
        let expected: Vec<_> = text.chars().map(String::from).collect();
        assert_eq!(children(&grammar, &table, text), Some(expected), "{text}");
    }
    assert_eq!(children(&grammar, &table, "xy"), None);
}

#[test]
fn a_different_field_keeps_alternatives_apart() {
    let mut grammar = grammar();
    let joined = states(&grammar);
    let production = second(&grammar);
    let mut rules = grammar.rules.values_mut().flatten();
    let rule = rules.find(|rule| rule.production_id == production).unwrap();
    rule.fields.push((FieldId(0), 0));
    grammar.fields.insert(FieldId(0), "name".into());
    assert_eq!(states(&grammar), joined + 3);
}

#[test]
fn a_different_alias_keeps_alternatives_apart() {
    let mut grammar = grammar();
    let joined = states(&grammar);
    let aliases = vec![Some("b".into()), None, None];
    grammar
        .alias_sequences
        .insert(second(&grammar), AliasSequence { aliases });
    assert_eq!(states(&grammar), joined + 3);
}

#[test]
fn only_a_precedence_that_still_counts_keeps_alternatives_apart() {
    let grammar = grammar();
    let joined = states(&grammar);
    let with = |step: Option<usize>, dynamic| {
        let mut steps = vec![(Level::Unranked, None); 3];
        if let Some(step) = step {
            steps[step].0 = Level::Number(1);
        }
        let production = ProductionPrecedence { steps, dynamic };
        let mut precedences = StepPrecedences::default();
        for rule in grammar.rules.values().flatten() {
            let mut production = production.clone();
            if rule.production_id != second(&grammar) {
                production = ProductionPrecedence {
                    steps: vec![(Level::Unranked, None); 3],
                    dynamic: 0,
                };
            }
            precedences
                .productions
                .insert(rule.production_id, production);
        }
        build(&grammar, &precedences).state_count
    };
    // A step counts until the parser has read the child after it.
    assert_eq!(with(None, 0), joined);
    assert_eq!(with(Some(0), 0), joined + 1);
    assert_eq!(with(Some(1), 0), joined + 2);
    assert_eq!(with(Some(2), 0), joined + 3);
    assert_eq!(with(None, 1), joined + 3);
}

/// Every action cell that holds more than one action.
fn conflicts(table: &ParseTable) -> Vec<&[Action]> {
    let cells = table.action_table.iter().flatten();
    cells
        .filter(|cell| cell.len() > 1)
        .map(Vec::as_slice)
        .collect()
}

/// `s = item "x" "y" | "p" item "x" "z"`, `item = "a" | "p" "b" | "b"`.
///
/// After `pb` both `item = "p" "b"` and `item = "b"` are complete. If the
/// last alternative took the number of the first, it would move ahead.
#[test]
fn tied_reductions_keep_their_order() {
    let mut builder = GrammarBuilder::new("tie");
    for name in ["a", "b", "p", "x", "y", "z"] {
        builder = builder.token(name, name);
    }
    let grammar = numbered(
        builder
            .rule("s", vec!["item", "x", "y"])
            .rule("s", vec!["p", "item", "x", "z"])
            .rule("item", vec!["a"])
            .rule("item", vec!["p", "b"])
            .rule("item", vec!["b"])
            .start("s")
            .build(),
    );
    let table = build(&grammar, &StepPrecedences::default());
    let conflicts = conflicts(&table);
    let [[Action::Reduce(first), Action::Reduce(second)]] = conflicts[..] else {
        panic!("expected one tie, found {conflicts:?}");
    };
    let length = |rule: &RuleId| table.rules[usize::from(rule.0)].rhs_len;
    assert_eq!((length(first), length(second)), (2, 1));
}

/// `s = item "x" "y" | "b" item "x" "z"`, `item = "a" | | "b"`.
///
/// After `b` both the empty alternative and `item = "b"` are complete. They
/// keep their order, and neither is taken for the other.
#[test]
fn an_empty_alternative_stands_only_for_itself() {
    for empty in [vec![], vec![Symbol::Epsilon]] {
        let mut builder = GrammarBuilder::new("empty");
        for name in ["a", "b", "x", "y", "z"] {
            builder = builder.token(name, name);
        }
        let mut grammar = builder
            .rule("s", vec!["item", "x", "y"])
            .rule("s", vec!["b", "item", "x", "z"])
            .rule("item", vec!["a"])
            .rule("item", vec![])
            .rule("item", vec!["b"])
            .start("s")
            .build();
        let rules = grammar.rules.values_mut().flatten();
        for rule in rules.filter(|rule| matches!(rule.rhs[..], [] | [Symbol::Epsilon])) {
            rule.rhs.clone_from(&empty);
        }
        let grammar = numbered(grammar);
        let table = build(&grammar, &StepPrecedences::default());
        let conflicts = conflicts(&table);
        let [[Action::Reduce(first), Action::Reduce(second)]] = conflicts[..] else {
            panic!("expected one tie, found {conflicts:?}");
        };
        let length = |rule: &RuleId| table.rules[usize::from(rule.0)].rhs_len;
        assert_eq!((length(first), length(second)), (0, 1), "{empty:?}");
        for text in ["axy", "xy", "bxy", "baxz", "bxz", "bbxz"] {
            let tokens = children(&grammar, &table, text).map(|tokens| tokens.concat());
            assert_eq!(tokens.as_deref(), Some(text), "{empty:?}");
        }
    }
}

/// `s = item "x" "y" | "b" "x" "z"`, `item = "a" | "b" | "b"`, where the last
/// two alternatives have level 1 and a named level.
///
/// The level of the last tied reduction decides about the shift of `x`. It
/// has to stay the named one, which does not outrank the shift.
#[test]
fn the_last_tied_reduction_still_ranks_the_shift() {
    let mut builder = GrammarBuilder::new("levels");
    for name in ["a", "b", "x", "y", "z"] {
        builder = builder.token(name, name);
    }
    let grammar = numbered(
        builder
            .rule("s", vec!["item", "x", "y"])
            .rule("s", vec!["b", "x", "z"])
            .rule("item", vec!["a"])
            .rule("item", vec!["b"])
            .rule("item", vec!["b"])
            .start("s")
            .build(),
    );
    let named = Level::Named(0);
    let mut steps = StepPrecedences {
        orderings: vec![vec![RankedEntry::Named(0), RankedEntry::Named(1)]],
        ..Default::default()
    };
    let item = grammar.rules.values().find(|rules| rules.len() == 3);
    for (rule, level) in item.unwrap().iter().zip([named, Level::Number(1), named]) {
        let production = ProductionPrecedence {
            steps: vec![(level, None)],
            dynamic: 0,
        };
        steps.productions.insert(rule.production_id, production);
    }
    let table = build(&grammar, &steps);
    let conflicts = conflicts(&table);
    assert!(
        matches!(conflicts[..], [[Action::Shift(_), ..]]),
        "{conflicts:?}"
    );
}

/// `s = | "a"`. Each rule holds one symbol, but only the second pops one.
#[test]
fn a_token_does_not_share_the_reduction_of_an_empty_alternative() {
    let builder = GrammarBuilder::new("optional_token")
        .token("a", "a")
        .rule("s", vec![])
        .rule("s", vec!["a"])
        .start("s");
    let grammar = numbered(builder.build());
    let table = build(&grammar, &StepPrecedences::default());
    let forest = Driver::new(&table)
        .parse_tokens([(1, 0, 1)])
        .expect("a single token is valid");
    let view = forest.view();
    let [root] = *view.roots() else {
        panic!("one tree expected");
    };
    assert_eq!((view.span(root).start, view.span(root).end), (0, 1));
    assert_eq!(view.best_children(root).len(), 1);
}

/// Choices on `b` where the marks `b` before and after an optional `=` form two
/// repetitions. `last` ends the rule.
fn choices_between_repetitions(last: &[&'static str], declared: bool) -> usize {
    let after = |start: &[&'static str]| [start, last].concat();
    let builder = GrammarBuilder::new("repetitions")
        .token("k", "k")
        .token("b", "b")
        .token("equal", "=")
        .token("v", "v")
        .rule("s", after(&["k", "marks", "equal", "marks"]))
        .rule("s", after(&["k", "marks", "marks"]))
        .rule("marks", vec!["b"])
        .rule("marks", vec!["marks", "b"])
        .start("s");
    let grammar = numbered(builder.build());
    let id = |name| {
        let mut names = grammar.rule_names.iter();
        *names.find(|(_, known)| *known == name).unwrap().0
    };
    let mut steps = StepPrecedences::default();
    if declared {
        steps.repetitions.insert(id("marks"));
    }
    let table = build(&grammar, &steps);
    let mark = grammar.tokens.iter().find(|(_, token)| token.name == "b");
    let mark = *mark.unwrap().0;
    let states = (0..table.state_count).map(|state| adze_ir::StateId(state as u16));
    states
        .filter(|&state| table.actions(state, mark).len() > 1)
        .count()
}

/// Tree-sitter's first repetition takes every element that it can. If the rule
/// goes on with another element, or the author wrote the repetition out, both
/// readings stay.
#[test]
fn a_repetition_does_not_start_again_beside_itself() {
    assert_eq!(choices_between_repetitions(&["v"], true), 0);
    assert_ne!(choices_between_repetitions(&["v"], false), 0);
    assert_ne!(choices_between_repetitions(&["b"], true), 0);
    assert_ne!(choices_between_repetitions(&["marks", "v"], true), 0);
}

/// Whether an element of two parts keeps its own reduction beside
/// `items = items "a"`, which has the same left side and length.
fn first_of_two_parts_is_kept(declared: bool) -> bool {
    let builder = GrammarBuilder::new("elements")
        .token("a", "a")
        .token("x", "x")
        .rule("s", vec!["items"])
        .rule("items", vec!["a"])
        .rule("items", vec!["items", "a"])
        .rule("items", vec!["x", "a"])
        .rule("items", vec!["items", "x", "a"])
        .start("s");
    let grammar = numbered(builder.build());
    let mut names = grammar.rule_names.iter();
    let items = *names.find(|(_, name)| *name == "items").unwrap().0;
    let mut steps = StepPrecedences::default();
    if declared {
        steps.repetitions.insert(items);
    }
    let table = build(&grammar, &steps);
    let mut rules = grammar.all_rules();
    let own = |rhs: &[Symbol]| rhs.len() == 2 && matches!(rhs, [Symbol::Terminal(_), _]);
    let own = rules.position(|rule| rule.lhs == items && own(&rule.rhs));
    let own = Action::Reduce(RuleId(own.unwrap() as u16));
    let mut cells = table.action_table.iter().flatten();
    cells.any(|cell| cell.contains(&own))
}

/// Tree-sitter counts the parts of an element without those read before it.
/// The choice between equal readings depends on that number.
#[test]
fn a_first_element_does_not_reduce_like_a_later_one() {
    assert!(first_of_two_parts_is_kept(true));
    assert!(!first_of_two_parts_is_kept(false));
}

/// Whether Tree-sitter has one state behind the `t` of `x a open` and of
/// `y a double`, where the longer of the last two tokens could win.
fn joined_beside(steps: impl Fn(SymbolId, SymbolId) -> StepPrecedences) -> bool {
    let mut builder = GrammarBuilder::new("beside");
    for name in ["x", "y", "t"] {
        builder = builder.token(name, name);
    }
    let grammar = numbered(
        builder
            .token("open", "[")
            .token("double", "[[")
            .rule("s", vec!["x", "a", "open"])
            .rule("s", vec!["y", "a", "double"])
            .rule("a", vec!["t"])
            .start("s")
            .build(),
    );
    let id = |name: &str| {
        let mut tokens = grammar.tokens.iter();
        *tokens.find(|(_, token)| token.name == name).unwrap().0
    };
    let (open, double, t) = (id("open"), id("double"), id("t"));
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let interference = [(double, open)].into();
    let steps = steps(double, open);
    let imported =
        build_imported_automaton(&grammar, &first_follow, &steps, &interference).unwrap();
    let (table, primary) = (imported.table, imported.primary_states);
    let behind = |token| {
        let state = table.actions(table.initial_state, id(token));
        let Action::Shift(state) = state[0] else {
            panic!("{state:?}")
        };
        let Action::Shift(state) = table.actions(state, t)[0] else {
            panic!("a token")
        };
        primary[usize::from(state.0)]
    };
    behind("x") == behind("y")
}

/// Tree-sitter joins states although tokens interfere, if one of them is a
/// keyword and the other the word, or if that can't happen in valid text.
#[test]
fn harmless_tokens_do_not_keep_reference_states_apart() {
    assert!(!joined_beside(|_, _| StepPrecedences::default()));
    assert!(joined_beside(|added, present| StepPrecedences {
        harmless: [(added, present)].into(),
        ..Default::default()
    }));
    assert!(joined_beside(|word, keyword| StepPrecedences {
        keywords: [(keyword, word)].into(),
        ..Default::default()
    }));
}

/// Whether Tree-sitter has one state behind the `t` of `a` and of `x a last`,
/// where only the first one can end the input. `tokens` are in its order.
fn joined_beside_the_end(tokens: [&str; 3]) -> bool {
    let grammar = numbered(
        GrammarBuilder::new("ends")
            .token("x", "x")
            .token("t", "t")
            .token("last", "l")
            .rule("s", vec!["a", "last"])
            .rule("s", vec!["a"])
            .rule("s", vec!["x", "a", "last"])
            .rule("a", vec!["t"])
            .start("s")
            .build(),
    );
    let id = |name: &str| {
        let mut tokens = grammar.tokens.iter();
        *tokens.find(|(_, token)| token.name == name).unwrap().0
    };
    let steps = StepPrecedences {
        tokens: tokens.map(id).into(),
        ..Default::default()
    };
    let first_follow = FirstFollowSets::compute(&grammar).unwrap();
    let interference = [(id("x"), id("last"))].into();
    let imported =
        build_contested_automaton(&grammar, &first_follow, &steps, &interference).unwrap();
    let (table, primary) = (imported.table, imported.primary_states);
    let next = |state, token| {
        let actions = table.actions(state, id(token));
        let Action::Shift(state) = actions[0] else {
            panic!("{actions:?}")
        };
        state
    };
    let alone = next(table.initial_state, "t");
    let behind = next(next(table.initial_state, "x"), "t");
    primary[usize::from(alone.0)] == primary[usize::from(behind.0)]
}

/// Tree-sitter takes the end of the input for the lexer's first token when it
/// asks whether tokens get in each other's way.
#[test]
fn the_end_of_the_input_interferes_like_the_first_token() {
    assert!(joined_beside_the_end(["t", "x", "last"]));
    assert!(!joined_beside_the_end(["x", "t", "last"]));
}
