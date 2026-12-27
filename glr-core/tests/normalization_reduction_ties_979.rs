//! The optional helper can move before or after the declared rules while
//! normalization preserves the same grammar. A tie anywhere in a reduction
//! set must keep the only routes to each possible suffix.
use adze_glr_core::{
    Action, Driver, FirstFollowSets, Forest, LexMode, ParseTable, build_lr1_automaton,
    lib_v2::build_lr1_automaton_v2, ts_lexer::NextToken,
};
use adze_ir::{
    Grammar, PrecedenceKind, ProductionId, Rule, Symbol,
    Symbol::{NonTerminal as Nt, Terminal as T},
    SymbolId, Token, TokenPattern,
};

fn suffix_grammar() -> Grammar {
    let [n, d, x, y, z, s, e, b, c] = [1, 2, 3, 4, 5, 6, 7, 8, 9].map(SymbolId);
    let mut g = Grammar::new("normalization_suffix".into());
    g.start_symbol = Some(s);
    for (id, name) in [(n, "n"), (d, "d"), (x, "x"), (y, "y"), (z, "z")] {
        g.tokens.insert(
            id,
            Token {
                name: name.into(),
                pattern: TokenPattern::String(name.into()),
                fragile: false,
            },
        );
    }
    for (pid, lhs, rhs) in [
        (0, s, vec![Symbol::Optional(Box::new(Nt(e))), T(d), T(x)]),
        (1, s, vec![Nt(b), T(d), T(y)]),
        (2, s, vec![Nt(c), T(d), T(z)]),
        (3, e, vec![T(n)]),
        (4, b, vec![Nt(e)]),
        (5, c, vec![Nt(e)]),
    ] {
        g.add_rule(Rule {
            lhs,
            rhs,
            precedence: (lhs == c).then_some(PrecedenceKind::Static(2)),
            associativity: None,
            fields: Vec::new(),
            production_id: ProductionId(pid),
        });
    }
    g
}

fn clean_leaves(forest: Forest, input: &[u32]) {
    let view = forest.view();
    let [root] = view.roots() else {
        panic!("expected one root, got {:?}", view.roots())
    };
    assert_eq!(view.kind(*root), 6);
    assert_eq!(view.span(*root).start, 0);
    assert_eq!(view.span(*root).end as usize, input.len());
    let mut pending = vec![*root];
    let mut leaves = Vec::new();
    while let Some(id) = pending.pop() {
        let error = view.error_meta(id);
        assert!(
            !error.missing && !error.is_error && error.cost == 0,
            "{input:?} {error:?}"
        );
        let children = view.best_children(id);
        if children.is_empty() && view.kind(id) <= 5 {
            assert_eq!(view.span(id).start as usize, leaves.len());
            leaves.push(view.kind(id));
            assert_eq!(view.span(id).end as usize, leaves.len());
        }
        pending.extend(children.iter().rev().copied());
    }
    assert_eq!(leaves, input);
}

fn check_suffixes(table: &ParseTable, streaming: bool) {
    for (source, tokens) in [
        ("ndx", &[1, 2, 3][..]),
        ("ndy", &[1, 2, 4]),
        ("ndz", &[1, 2, 5]),
        ("dx", &[2, 3]),
    ] {
        let mut driver = Driver::new(table);
        let forest = if streaming {
            driver.parse_streaming(
                source,
                |_, i, _| {
                    tokens.get(i).map(|&kind| NextToken {
                        kind,
                        start: i as u32,
                        end: i as u32 + 1,
                    })
                },
                None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
            )
        } else {
            driver.parse_tokens(
                tokens
                    .iter()
                    .enumerate()
                    .map(|(i, &id)| (id, i as u32, i as u32 + 1)),
            )
        }
        .unwrap_or_else(|error| panic!("{source}: {error:?}"));
        clean_leaves(forest, tokens);
    }
}

fn normalized(rank_first: bool) -> (Grammar, FirstFollowSets) {
    let mut grammar = suffix_grammar();
    if rank_first {
        // Change only B and C's declaration order. Keep S, production
        // slots, precedence levels and accepted input identical.
        grammar.rules.swap_indices(2, 3);
    }
    let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    (grammar, sets)
}

#[test]
fn every_normalized_reduction_is_visible_in_both_table_encodings() {
    for rank_first in [false, true] {
        let (g, first) = normalized(rank_first);
        for table in [
            build_lr1_automaton(&g, &first).unwrap(),
            build_lr1_automaton_v2(&g, &first).unwrap(),
        ] {
            let state = table.goto(table.initial_state, SymbolId(7)).unwrap();
            let actions = match table.actions(state, SymbolId(2)) {
                [Action::Fork(alternatives)] => alternatives.as_slice(),
                actions => actions,
            };
            let expected = g
                .all_rules_with_ids()
                .filter_map(|(id, rule)| {
                    (rule.rhs == [Nt(SymbolId(7))]).then_some(Action::Reduce(id))
                })
                .collect::<Vec<_>>();
            assert_eq!(expected.len(), 3);
            assert_eq!(actions.len(), 3, "{actions:?} expected {expected:?}");
            for reduce in expected {
                assert!(actions.contains(&reduce), "{actions:?} lost {reduce:?}");
            }
        }
    }
}

#[test]
fn fixed_tokens_keep_the_unique_suffixes() {
    for rank_first in [false, true] {
        let (g, first) = normalized(rank_first);
        check_suffixes(&build_lr1_automaton(&g, &first).unwrap(), false);
    }
}

#[test]
fn streaming_keeps_the_unique_suffixes() {
    for rank_first in [false, true] {
        let (g, first) = normalized(rank_first);
        check_suffixes(&build_lr1_automaton(&g, &first).unwrap(), true);
    }
}
