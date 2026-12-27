//! Each stack reads the token that its own lex mode finds (#928).

use adze_glr_core::{
    Action, Driver, FirstFollowSets, Forest, LexMode, ParseTable, StateId, SymbolId,
    build_lr1_automaton, ts_lexer::NextToken,
};
use adze_ir::builder::GrammarBuilder;
use std::collections::{BTreeMap, BTreeSet};

#[path = "support/trees.rs"]
mod support;
use support::trees;

type Rules<'a> = &'a [(&'a str, &'a [&'a str])];

/// Longest-match lexing of the tokens that one lex mode allows.
struct Lexer {
    modes: BTreeMap<u16, Vec<(String, u32)>>,
    eof: u32,
}

impl Lexer {
    fn new(table: &ParseTable) -> Self {
        let mut modes = BTreeMap::<u16, Vec<(String, u32)>>::new();
        for (state, mode) in table.lex_modes.iter().enumerate() {
            let tokens = modes.entry(mode.lex_state).or_default();
            for (id, token) in &table.grammar.tokens {
                let entry = (token.name.clone(), u32::from(id.0));
                let allowed = !table.actions(StateId(state as u16), *id).is_empty();
                if allowed && !tokens.contains(&entry) {
                    tokens.push(entry);
                }
            }
        }
        Self {
            modes,
            eof: u32::from(table.eof_symbol.0),
        }
    }

    fn next(&self, input: &str, at: usize, mode: LexMode) -> Option<NextToken> {
        let start = at + input[at..].len() - input[at..].trim_start().len();
        let (kind, end) = if start == input.len() {
            (self.eof, start)
        } else {
            let (text, kind) = self
                .modes
                .get(&mode.lex_state)?
                .iter()
                .filter(|(text, _)| input[start..].starts_with(text.as_str()))
                .max_by_key(|(text, _)| text.len())?;
            (*kind, start + text.len())
        };
        Some(NextToken {
            kind,
            start: start as u32,
            end: end as u32,
        })
    }
}

fn table(tokens: &[&str], rules: Rules) -> ParseTable {
    let mut builder = GrammarBuilder::new("lexical_branching");
    for token in tokens {
        builder = builder.token(token, token);
    }
    for (left, right) in rules {
        builder = builder.rule(left, right.to_vec());
    }
    let mut grammar = builder.start("S").build();
    let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    build_lr1_automaton(&grammar, &sets).unwrap()
}

fn show(forest: &Forest) -> BTreeSet<String> {
    fn text(tree: &support::Tree, forest: &Forest, id: u32) -> String {
        let view = forest.view();
        let children: Vec<_> = tree
            .children(id)
            .iter()
            .map(|&child| text(tree, forest, child))
            .collect();
        let span = view.span(id);
        let kind = view.kind(id);
        format!("({kind}@{}-{}{})", span.start, span.end, children.concat())
    }
    trees(forest)
        .iter()
        .map(|tree| text(tree, forest, tree.root))
        .collect()
}

fn parse(table: &ParseTable, input: &str) -> Result<BTreeSet<String>, String> {
    let lexer = Lexer::new(table);
    let forest = Driver::new(table)
        .parse_streaming(
            input,
            |input: &str, at: usize, mode| lexer.next(input, at, mode),
            None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
        )
        .map_err(|error| error.to_string())?;
    let view = forest.view();
    let mut pending: Vec<_> = view.roots().to_vec();
    while let Some(id) = pending.pop() {
        let meta = view.error_meta(id);
        if meta.missing || meta.is_error || meta.cost > 0 {
            return Err("recovered".into());
        }
        pending.extend(view.best_children(id));
    }
    Ok(show(&forest))
}

/// Every parse, one stack at a time. `None` when there are too many steps.
fn reference(table: &ParseTable, input: &str) -> Option<BTreeSet<String>> {
    struct Stack {
        states: Vec<StateId>,
        nodes: Vec<(String, usize, usize)>,
        at: usize,
        token: Option<NextToken>,
    }
    let lexer = Lexer::new(table);
    let mut found = BTreeSet::new();
    let mut pending = vec![Stack {
        states: vec![table.initial_state],
        nodes: vec![],
        at: 0,
        token: None,
    }];
    let mut steps = 0;
    while let Some(stack) = pending.pop() {
        steps += 1;
        if steps > 20_000 || stack.states.len() > 60 {
            return None;
        }
        let top = *stack.states.last()?;
        let mode = table.lex_mode(top);
        let Some(token) = stack.token.or_else(|| lexer.next(input, stack.at, mode)) else {
            continue;
        };
        let symbol = SymbolId(token.kind as u16);
        let mut actions: Vec<_> = table.actions(top, symbol).to_vec();
        while let Some(action) = actions.pop() {
            let mut states = stack.states.clone();
            let mut nodes = stack.nodes.clone();
            match action {
                Action::Fork(inner) => actions.extend(inner),
                Action::Shift(to) => {
                    let (start, end) = (token.start as usize, token.end as usize);
                    states.push(to);
                    nodes.push((format!("({}@{start}-{end})", token.kind), start, end));
                    pending.push(Stack {
                        states,
                        nodes,
                        at: end,
                        token: None,
                    });
                }
                Action::Reduce(rule) => {
                    let rule = &table.rules[usize::from(rule.0)];
                    let width = usize::from(rule.rhs_len);
                    let children = nodes.split_off(nodes.len() - width);
                    states.truncate(states.len() - width);
                    let at = token.start as usize;
                    let start = children.first().map_or(at, |child| child.1);
                    let end = children.last().map_or(at, |child| child.2);
                    let text: String = children.into_iter().map(|child| child.0).collect();
                    let Some(to) = table.goto(*states.last()?, rule.lhs) else {
                        continue;
                    };
                    states.push(to);
                    nodes.push((format!("({}@{start}-{end}{text})", rule.lhs.0), start, end));
                    pending.push(Stack {
                        states,
                        nodes,
                        at: stack.at,
                        token: Some(token),
                    });
                }
                Action::Accept if nodes.len() == 1 => {
                    found.insert(nodes[0].0.clone());
                }
                _ => {}
            }
        }
    }
    Some(found)
}

/// A statement is a declaration such as `n<n<n>> n;` or an expression.
fn generics() -> ParseTable {
    table(
        &["n", "<", ">", ">>", ";"],
        &[
            ("S", &["T", "n", ";"]),
            ("S", &["E", ";"]),
            ("T", &["n"]),
            ("T", &["n", "<", "T", ">"]),
            ("E", &["E", ">>", "n"]),
            ("E", &["E", ">", "n"]),
            ("E", &["E", "<", "n"]),
            ("E", &["n"]),
        ],
    )
}

#[test]
fn closing_generics_are_not_read_as_a_shift() {
    let table = generics();
    for input in [
        "n<n<n>>n;",
        "n<n<n<n>>>n;",
        "n<n<n<n<n>>>>n;",
        "n < n < n > > n;",
        "n>>n;",
        "n<n>>n>n;",
    ] {
        let expected = reference(&table, input).unwrap();
        assert!(!expected.is_empty(), "{input}");
        assert_eq!(parse(&table, input), Ok(expected), "{input}");
    }
}

#[test]
fn stacks_that_read_different_tokens_join_again() {
    // Two contexts for `m n`: one reads `>>` next, the other `>` twice.
    let table = table(
        &["m", "n", ">", ">>"],
        &[
            ("S", &["L"]),
            ("L", &["L", "I"]),
            ("L", &["I"]),
            ("I", &["x", ">>"]),
            ("I", &["y", ">", ">"]),
            ("x", &["p", "n"]),
            ("y", &["q", "n"]),
            ("p", &["m"]),
            ("q", &["m"]),
        ],
    );
    let found = parse(&table, "mn>>").unwrap();
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(Some(found), reference(&table, "mn>>"));
    assert_eq!(parse(&table, "mn> >").unwrap().len(), 1);
    // 2^200 parses, so the two readings must share one stack after each item.
    let lexer = Lexer::new(&table);
    let forest = Driver::new(&table)
        .parse_streaming(
            &"mn>>".repeat(200),
            |input: &str, at: usize, mode| lexer.next(input, at, mode),
            None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
        )
        .unwrap();
    assert_eq!(forest.view().roots().len(), 1);
}

#[test]
fn a_stack_without_a_token_does_not_take_another_stacks_token() {
    // Both contexts accept `b`, but the lexer finds one only in the first.
    let table = table(
        &["a", "b", "c"],
        &[
            ("S", &["x", "b"]),
            ("S", &["y", "b"]),
            ("S", &["y", "c"]),
            ("x", &["p", "a"]),
            ("y", &["q", "a"]),
            ("p", &["a"]),
            ("q", &["a"]),
        ],
    );
    let lexer = Lexer::new(&table);
    let c = table
        .grammar
        .tokens
        .iter()
        .find(|(_, token)| token.name == "c");
    let c = (String::from("c"), u32::from(c.unwrap().0.0));
    let count = |strict: bool| {
        let forest = Driver::new(&table)
            .parse_streaming(
                "aab",
                |input: &str, at: usize, mode: LexMode| {
                    let expects_c = lexer.modes[&mode.lex_state].contains(&c);
                    (!(strict && at == 2 && expects_c))
                        .then(|| lexer.next(input, at, mode))
                        .flatten()
                },
                None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
            )
            .unwrap();
        show(&forest).len()
    };
    assert_eq!(count(false), 2);
    assert_eq!(count(true), 1);
}

#[test]
fn an_error_after_split_tokens_is_the_same_as_without_the_split() {
    let table = generics();
    for input in ["n<n<n>>;", "n<n<n>>>>;", "n>>", "n<n<n>>n", ">>"] {
        let found = parse(&table, input);
        assert!(found.is_err(), "{input}: {found:?}");
        assert_eq!(reference(&table, input), Some(BTreeSet::new()), "{input}");
    }
}

#[test]
fn random_grammars_match_one_stack_at_a_time() {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut pick = move |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 16) as usize % bound
    };
    let tokens = ["a", "aa", "b", "ab"];
    let names = ["S", "A", "B"];
    let mut compared = 0;
    for _ in 0..1_500 {
        let mut rules: Vec<(&str, Vec<&str>)> = Vec::new();
        if pick(2) == 0 {
            // `a` becomes `A` or `B`, and each may expect other tokens next.
            rules.push(("A", vec!["a"]));
            rules.push(("B", vec!["a"]));
            for name in ["A", "B"] {
                let follow = [tokens[pick(4)], tokens[pick(4)], tokens[pick(4)]];
                let mut right = vec![name];
                right.extend(&follow[..1 + pick(3)]);
                rules.push(("S", right));
            }
        }
        for (index, name) in names.iter().enumerate() {
            for _ in 0..1 + pick(3) + usize::from(index == 0) {
                let right: Vec<&str> = (0..1 + pick(3))
                    .map(|_| match pick(8) {
                        choice @ 0..=3 => tokens[choice],
                        _ => names[pick(3)],
                    })
                    .collect();
                // A rule that only renames itself has infinitely many trees.
                if (right.len() > 1 || !names.contains(&right[0]) || index == 0)
                    && right != [*name]
                    && !rules.contains(&(name, right.clone()))
                {
                    rules.push((name, right));
                }
            }
        }
        if names
            .iter()
            .any(|name| rules.iter().all(|rule| rule.0 != *name))
        {
            continue;
        }
        let rules: Vec<_> = rules.iter().map(|(l, r)| (*l, r.as_slice())).collect();
        let table = table(&tokens, &rules);
        for _ in 0..12 {
            let input: String = (0..1 + pick(7)).map(|_| ["a", "a", "b"][pick(3)]).collect();
            let Some(expected) = reference(&table, &input) else {
                continue;
            };
            if expected.len() > 200 {
                continue;
            }
            let found = parse(&table, &input);
            if expected.is_empty() {
                assert!(found.is_err(), "{rules:?} {input}: {found:?}");
                continue;
            }
            assert_eq!(found.as_ref(), Ok(&expected), "{rules:?} {input}");
            compared += 1;
        }
    }
    // One token for all stacks loses parses in 24 of these inputs.
    assert!(compared > 1_000, "{compared}");
}
