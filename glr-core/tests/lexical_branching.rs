//! Stacks share one token, except where one reads a shorter operator (#928).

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
fn a_stack_without_a_token_takes_the_shared_one() {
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
    assert_eq!(count(true), 2);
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
    let tokens = [">", ">>", "=", ">="];
    let names = ["S", "A", "B"];
    let mut compared = 0;
    for _ in 0..1_500 {
        let mut rules: Vec<(&str, Vec<&str>)> = Vec::new();
        if pick(2) == 0 {
            // `>` becomes `A` or `B`, and each may expect other tokens next.
            rules.push(("A", vec![">"]));
            rules.push(("B", vec![">"]));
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
            let input: String = (0..1 + pick(7)).map(|_| [">", ">", "="][pick(3)]).collect();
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

/// Parse `>=>` repeated `items` times. Each item reads its last `>` as `>`, or
/// as `L`, which takes all the items after it too.
fn parse_items(items: usize) -> Result<Forest, String> {
    let table = table(
        &[">", "=", "L"],
        &[
            ("S", &["I"]),
            ("S", &["S", "I"]),
            ("I", &["P", "=", ">"]),
            ("I", &["Q", "=", "L"]),
            ("P", &[">"]),
            ("Q", &[">"]),
        ],
    );
    let lexer = Lexer::new(&table);
    let mut tokens = table.grammar.tokens.iter();
    let long = tokens.find(|(_, token)| token.name == "L").unwrap().0;
    let long = u32::from(long.0);
    Driver::new(&table)
        .parse_streaming(
            &">=>".repeat(items),
            |input: &str, at: usize, mode: LexMode| {
                let expects = &lexer.modes[&mode.lex_state];
                if at % 3 == 2 && expects.iter().any(|(_, kind)| *kind == long) {
                    return Some(NextToken {
                        kind: long,
                        start: at as u32,
                        end: input.len() as u32,
                    });
                }
                lexer.next(input, at, mode)
            },
            None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
        )
        .map_err(|error| error.to_string())
}

#[test]
fn stacks_that_wait_at_one_position_count_once() {
    // Both readings of the last item have the same text and share a token.
    assert_eq!(show(&parse_items(4).unwrap()).len(), 4);
    // More tokens end at the end of the input than stacks may be active.
    let forest = parse_items(Driver::MAX_ACTIVE_STACKS + 100).unwrap();
    assert_eq!(forest.view().roots().len(), 1);
}

/// A lexer may offer a token that its stack cannot use. No stack reads it if
/// the scanner has a better one, so it must not be the token for all.
#[test]
fn a_token_that_no_stack_reads_never_goes_first() {
    let mut grammar = GrammarBuilder::new("unread")
        .token("p", "p")
        .token("c", "c")
        .token("n", "n")
        .token("k", "k")
        .external("m")
        .rule("S", vec!["P", "c", "m"])
        .rule("S", vec!["Q", "c", "n"])
        .rule("S", vec!["Q", "c", "k"])
        .rule("P", vec!["p"])
        .rule("Q", vec!["p"])
        .start("S")
        .build();
    let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &sets).unwrap();
    let kind = |name: &str| {
        let mut tokens = table.grammar.tokens.iter();
        let token = tokens.find(|(_, token)| token.name == name);
        let id = token.map_or_else(|| table.grammar.externals[0].symbol_id, |(id, _)| *id);
        u32::from(id.0)
    };
    let (p, c, n, k, m) = (kind("p"), kind("c"), kind("n"), kind("k"), kind("m"));
    assert!(n < k);
    let eof = u32::from(table.eof_symbol.0);
    let token = |kind, at: usize, length: usize| {
        let (start, end) = (at as u32, (at + length) as u32);
        Some(NextToken { kind, start, end })
    };
    let forest = Driver::new(&table)
        .parse_streaming(
            "pcx",
            |_: &str, at: usize, mode: LexMode| match at {
                0 => token(p, at, 1),
                1 => token(c, at, 1),
                2 if mode.external_lex_state != 0 => token(n, at, 1),
                2 => token(k, at, 1),
                _ => token(eof, at, 0),
            },
            Some(|_: &str, at: usize, valid: &[bool], _: LexMode| {
                (at == 2 && valid == [true])
                    .then(|| token(m, at, 1))
                    .flatten()
            }),
        )
        .unwrap();
    // `m` and `k` are the same text, so all stacks take the lexer's `k`.
    assert_eq!(show(&forest).len(), 1);
}

/// Parse with one reading per rule of `S`. `lex` gets the text and whether the
/// mode allows a token, and returns the token's name and range.
fn parse_with(
    table: &ParseTable,
    input: &str,
    lex: impl Fn(&str, usize, &dyn Fn(&str) -> bool) -> Option<(&'static str, usize, usize)>,
) -> Result<BTreeSet<String>, String> {
    let lexer = Lexer::new(table);
    let kind = |name: &str| {
        let mut tokens = table.grammar.tokens.iter();
        tokens
            .find(|(_, token)| token.name == name)
            .map(|(id, _)| u32::from(id.0))
    };
    let forest = Driver::new(table)
        .parse_streaming(
            input,
            |input: &str, at: usize, mode: LexMode| {
                if at == input.len() {
                    return lexer.next(input, at, mode);
                }
                let expected = &lexer.modes[&mode.lex_state];
                let allows = |name: &str| expected.iter().any(|(known, _)| known == name);
                let (name, start, end) = lex(input, at, &allows)?;
                Some(NextToken {
                    kind: kind(name)?,
                    start: start as u32,
                    end: end as u32,
                })
            },
            None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
        )
        .map_err(|error| error.to_string())?;
    Ok(show(&forest))
}

/// As in a Go `switch`: after `;` one stack has closed the list and expects
/// the keyword `default`. The other expects a statement, which may be a label,
/// and would read the same text as a name.
#[test]
fn a_keyword_is_not_read_as_a_name_by_another_stack() {
    let table = table(
        // For the same text the token declared first wins.
        &["default", "name", ":", ";"],
        &[
            ("S", &["C", "default", ":", "name"]),
            ("S", &["L"]),
            ("C", &["R", ";"]),
            ("R", &["L"]),
            ("L", &["L", ";", "St"]),
            ("L", &["St"]),
            ("St", &["name"]),
            ("St", &["name", ":", "name"]),
        ],
    );
    let lex = |input: &str, at: usize, allows: &dyn Fn(&str) -> bool| {
        let rest = &input[at..];
        let length = rest.find([':', ';']).unwrap_or(rest.len());
        Some(match &rest[..length] {
            "" if rest.starts_with(':') => (":", at, at + 1),
            "" => (";", at, at + 1),
            "default" if allows("default") => ("default", at, at + length),
            _ => ("name", at, at + length),
        })
    };
    let kind = |name: &str| {
        let mut tokens = table.grammar.tokens.iter();
        tokens.find(|(_, token)| token.name == name).unwrap().0.0
    };
    let found = parse_with(&table, "a;default:b", lex).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let keyword = format!("({}@2-9)", kind("default"));
    assert!(found.iter().all(|tree| tree.contains(&keyword)));
    // The statement stack still reads its names.
    assert_eq!(parse_with(&table, "a;b:c", lex).unwrap().len(), 1);
}

/// As between two Go struct fields: one stack reads the line end as a token.
/// The other does not expect one and would skip it as white space.
#[test]
fn a_line_end_is_not_skipped_by_another_stack() {
    let table = table(
        &["p", "k", "name", "newline"],
        &[
            ("S", &["P", "k", "newline", "name"]),
            ("S", &["Q", "k", "name"]),
            ("P", &["p"]),
            ("Q", &["p"]),
        ],
    );
    let lex = |input: &str, at: usize, allows: &dyn Fn(&str) -> bool| {
        let next = |at: usize| match &input[at..=at] {
            "p" => ("p", at, at + 1),
            "k" => ("k", at, at + 1),
            _ => ("name", at, at + 1),
        };
        match &input[at..=at] {
            "\n" if allows("newline") => Some(("newline", at, at + 1)),
            "\n" => Some(next(at + 1)),
            _ => Some(next(at)),
        }
    };
    let both = parse_with(&table, "pk\nx", lex).unwrap();
    assert_eq!(both.len(), 1, "{both:?}");
    let newline = table.grammar.tokens.iter();
    let newline = newline
        .filter(|(_, token)| token.name == "newline")
        .map(|(id, _)| format!("({}@2-3)", id.0));
    for newline in newline {
        assert!(both.iter().all(|tree| tree.contains(&newline)));
    }
    assert_eq!(parse_with(&table, "pkx", lex).unwrap().len(), 1);
}

/// Only an operator can be split. Another stack's shorter word is not a token.
#[test]
fn a_word_is_never_split() {
    let table = table(
        &["p", "in", "int", "x"],
        &[
            ("S", &["P", "p", "int"]),
            ("S", &["Q", "p", "in", "x"]),
            ("P", &["p"]),
            ("Q", &["p"]),
        ],
    );
    let lex = |input: &str, at: usize, allows: &dyn Fn(&str) -> bool| match &input[at..] {
        rest if rest.starts_with('p') => Some(("p", at, at + 1)),
        "int" if allows("int") => Some(("int", at, at + 3)),
        rest if rest.starts_with("in") => Some(("in", at, at + 2)),
        _ => Some(("x", at, at + 1)),
    };
    let mut tokens = table.grammar.tokens.iter();
    let int = tokens.find(|(_, token)| token.name == "int").unwrap().0;
    let int = format!("({}@2-5)", int.0);
    for (input, whole) in [("ppint", true), ("ppinx", false)] {
        let found = parse_with(&table, input, lex).unwrap();
        assert_eq!(found.len(), 1, "{input}: {found:?}");
        assert!(found.iter().all(|tree| tree.contains(&int) == whole));
    }
}
