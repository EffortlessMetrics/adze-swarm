//! Use real LR item sets so required recursive shifts and automatic
//! extra shifts both appear as same-state actions on the same token.
use adze_glr_core::{
    Driver, FirstFollowSets, Forest, LexMode, ParseTable, build_lr1_automaton, driver::GlrError,
    lib_v2::build_lr1_automaton_v2, ts_lexer::NextToken,
};
use adze_ir::{SymbolId, builder::GrammarBuilder};

fn tables() -> impl Iterator<Item = ParseTable> {
    let grammar = GrammarBuilder::new("recursive_extra")
        .token("t", "t")
        .token("x", "x")
        .token("y", "y")
        .extra("t")
        .rule("s", vec!["t", "s", "x"])
        .rule("s", vec!["y"])
        .start("s")
        .build();
    // Move the dual-role terminal away from the dense ACTION columns.
    let mut sparse = grammar.clone();
    let before = sparse.extras[0];
    let after = SymbolId(97);
    let t = sparse.tokens.shift_remove(&before).unwrap();
    sparse.tokens.insert(after, t);
    if let Some(name) = sparse.rule_names.shift_remove(&before) {
        sparse.rule_names.insert(after, name);
    }
    sparse.extras[0] = after;
    for symbol in sparse
        .rules
        .values_mut()
        .flatten()
        .flat_map(|rule| &mut rule.rhs)
    {
        if let adze_ir::Symbol::Terminal(id) = symbol
            && *id == before
        {
            *id = after;
        }
    }
    let layouts = [grammar, sparse]
        .into_iter()
        .flat_map(|grammar| {
            let sets = FirstFollowSets::compute(&grammar).unwrap();
            [
                build_lr1_automaton(&grammar, &sets).unwrap(),
                build_lr1_automaton_v2(&grammar, &sets).unwrap(),
            ]
        })
        .flat_map(|canonical| {
            let direct = canonical.clone().remap_goto_to_direct_symbol_id();
            let mapped = direct.clone().remap_goto_to_nonterminal_map();
            let layouts = [canonical, direct, mapped];
            #[cfg(feature = "serialization")]
            let layouts =
                layouts.map(|table| ParseTable::from_bytes(&table.to_bytes().unwrap()).unwrap());
            layouts
        });
    #[cfg(feature = "serialization")]
    let layouts = layouts.chain(previous_tables());
    layouts
}

// Frozen v2 postcard from the canonical builder followed by
// remap_goto_to_direct_symbol_id() at c4702178b637d821c3631e2cb45218bdaf65b17f.
// It has no terminal columns carrying self-edges. Do not regenerate it
// through the current remapper when testing a previous consumer.
#[cfg(feature = "serialization")]
fn previous_tables() -> [ParseTable; 2] {
    const DIRECT_V2: &[u8] = &[
        2, 244, 2, 10, 5, 0, 1, 0, 1, 0, 1, 0, 2, 0, 5, 0, 1, 0, 4, 0, 1, 0, 5, 0, 5, 1, 1, 1, 1,
        0, 2, 0, 0, 0, 5, 1, 2, 1, 0, 3, 0, 0, 0, 5, 0, 1, 0, 4, 0, 1, 0, 5, 0, 5, 0, 1, 0, 5, 1,
        1, 1, 0, 0, 5, 0, 1, 0, 6, 1, 0, 8, 0, 0, 5, 0, 1, 0, 7, 1, 0, 9, 0, 0, 5, 1, 1, 0, 1, 0,
        8, 0, 0, 0, 5, 0, 1, 0, 9, 1, 1, 0, 0, 0, 10, 5, 0, 0, 0, 0, 3, 5, 0, 0, 0, 0, 6, 5, 0, 0,
        0, 0, 0, 5, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 7, 5, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 5, 0, 0,
        0, 0, 0, 5, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 4, 1, 116, 1, 0, 0, 1, 1, 0, 1, 1, 120, 1, 0,
        0, 1, 0, 0, 2, 1, 121, 1, 0, 0, 1, 0, 0, 3, 1, 115, 1, 1, 0, 0, 0, 0, 4, 10, 5, 5, 1, 1, 2,
        2, 3, 3, 4, 4, 5, 0, 5, 5, 1, 2, 3, 4, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 4, 3, 4, 1, 1,
        4, 4, 1, 5, 4, 15, 114, 101, 99, 117, 114, 115, 105, 118, 101, 95, 101, 120, 116, 114, 97,
        1, 4, 2, 4, 3, 0, 1, 1, 4, 0, 2, 0, 0, 0, 0, 4, 1, 0, 3, 0, 0, 0, 1, 3, 1, 1, 116, 0, 1,
        116, 0, 2, 1, 120, 0, 1, 120, 0, 3, 1, 121, 0, 1, 121, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 2, 0,
        0, 1, 1, 0, 4, 1, 1, 116, 2, 1, 120, 3, 1, 121, 4, 1, 115, 0, 0, 0, 1, 4, 0, 0, 0, 0, 0, 0,
        4, 0, 10, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 2, 0, 2, 0, 2, 0, 1, 0, 2, 0, 0, 2, 0, 0, 2, 0, 0,
        0, 0, 0,
    ];
    let old = ParseTable::from_bytes(DIRECT_V2).unwrap();
    assert_eq!(old.to_bytes().unwrap(), DIRECT_V2);
    let mapped = old.clone().remap_goto_to_nonterminal_map();
    [old, mapped]
}

#[test]
fn terminal_edges_do_not_become_nonterminal_gotos() {
    for table in tables() {
        let extra = token(&table, "t");
        for state in 0..table.state_count {
            let from = adze_ir::StateId(state as u16);
            assert_eq!(table.goto(from, extra), None);
        }
        assert!(
            table
                .goto(table.initial_state, table.start_symbol)
                .is_some()
        );
    }
}

fn token(table: &ParseTable, name: &str) -> SymbolId {
    table
        .grammar
        .tokens
        .iter()
        .find(|(_, t)| t.name == name)
        .map(|(&id, _)| id)
        .unwrap()
}

fn routes(table: &ParseTable, source: &str) -> [(&'static str, Result<Forest, GlrError>); 3] {
    let lex = |pos: usize| {
        let start = pos as u32;
        let (kind, end) = if pos == source.len() {
            (table.eof_symbol, start)
        } else {
            (token(table, &source[pos..pos + 1]), start + 1)
        };
        (u32::from(kind.0), start, end)
    };
    let streaming = Driver::new(table).parse_streaming(
        source,
        |_, pos, _| {
            let (kind, start, end) = lex(pos);
            Some(NextToken { kind, start, end })
        },
        None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
    );
    [
        (
            "explicit",
            Driver::new(table).parse_tokens((0..=source.len()).map(lex)),
        ),
        (
            "implicit",
            Driver::new(table).parse_tokens((0..source.len()).map(lex)),
        ),
        ("streaming", streaming),
    ]
}

#[test]
fn recursive_shifts_keep_each_token_while_trivia_advances_without_a_child() {
    for table in tables() {
        for (source, positions) in [
            ("tttyxxx", vec![0, 1, 2, 3, 4, 5, 6]),
            ("ttttyxxxx", vec![0, 1, 2, 3, 4, 5, 6, 7, 8]),
            ("tttytxxxt", vec![0, 1, 2, 3, 5, 6, 7]),
            ("tyttx", vec![0, 1, 4]),
            ("yt", vec![0]),
        ] {
            let expected = positions
                .iter()
                .map(|&pos| {
                    (
                        u32::from(token(&table, &source[pos..pos + 1]).0),
                        pos as u32..pos as u32 + 1,
                    )
                })
                .collect::<Vec<_>>();
            for (route, result) in routes(&table, source) {
                let forest = result.unwrap_or_else(|e| panic!("{source} {route}: {e}"));
                let view = forest.view();
                let [root] = view.roots() else {
                    panic!("expected one root for {source} {route}")
                };
                assert_eq!(view.kind(*root), u32::from(table.start_symbol.0));
                let span = view.span(*root);
                assert_eq!(
                    span.start..span.end,
                    0..*positions.last().unwrap() as u32 + 1
                );
                let mut pending = vec![*root];
                let mut leaves = Vec::new();
                while let Some(id) = pending.pop() {
                    let meta = view.error_meta(id);
                    assert!(!meta.missing && !meta.is_error, "{source} {route}");
                    let children = view.best_children(id);
                    if children.is_empty() {
                        let span = view.span(id);
                        leaves.push((view.kind(id), span.start..span.end));
                    } else {
                        pending.extend(children.iter().rev());
                    }
                }
                assert_eq!(leaves, expected, "{source} {route}");
            }
        }
    }
}

#[test]
fn missing_close_after_a_recursive_shift_cannot_produce_a_clean_tree() {
    let source = "tttyxx";
    for table in tables() {
        let close = token(&table, "x");
        for (route, result) in routes(&table, source) {
            match result {
                Err(GlrError::UnexpectedToken(error)) => {
                    assert!(error.found_is_eof, "{route}: {error:?}");
                    assert_eq!((error.byte_start, error.byte_end), (6, 6));
                    assert_eq!(error.expected, [close], "{route}");
                }
                Ok(forest) => {
                    let view = forest.view();
                    let mut pending = view.roots().to_vec();
                    let mut inserted = Vec::new();
                    while let Some(id) = pending.pop() {
                        if view.error_meta(id).missing {
                            let span = view.span(id);
                            inserted.push((view.kind(id), span.start..span.end));
                        }
                        pending.extend(view.best_children(id).iter().rev());
                    }
                    assert_eq!(inserted, [(u32::from(close.0), 6..6)], "{route}");
                }
                Err(other) => panic!("{route}: unexpected refusal {other}"),
            }
        }
    }
}

#[test]
fn expectations_distinguish_required_shifts_from_automatic_extras() {
    for mut table in tables() {
        let t = token(&table, "t");
        let y = token(&table, "y");
        let x = token(&table, "x");
        for mirror in [false, true] {
            if mirror {
                table.extras.push(t);
            }
            for (source, mut expected) in
                [("x", vec![t, y]), ("ttt", vec![t, y]), ("tttyy", vec![x])]
            {
                expected.sort_unstable();
                let [(route, result), ..] = routes(&table, source);
                let Err(GlrError::UnexpectedToken(error)) = result else {
                    panic!("{source} {route}: expected a structured refusal");
                };
                assert_eq!(error.found_is_eof, source == "ttt");
                assert_eq!(
                    error.byte_start..error.byte_end,
                    source.len() - usize::from(!error.found_is_eof)..source.len()
                );
                assert_eq!(
                    error.expected, expected,
                    "{source} {route} mirrored={mirror}"
                );
            }
        }
    }
}

#[test]
fn an_unexpanded_rule_cannot_make_a_trivia_shift_required() {
    // FIRST(dead) is empty. After the first t, GOTO(prefix) exists,
    // but closure does not predict prefix → • t in this state.
    let grammar = GrammarBuilder::new("unexpanded_prefix")
        .token("t", "t")
        .token("x", "x")
        .extra("t")
        .rule("s", vec!["t", "prefix", "dead"])
        .rule("s", vec!["t", "x"])
        .rule("prefix", vec!["t"])
        .rule("dead", vec!["dead"])
        .start("s")
        .build();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let canonical = build_lr1_automaton(&grammar, &sets).unwrap();
    for table in [
        canonical.clone(),
        canonical.remap_goto_to_direct_symbol_id(),
    ] {
        for (route, result) in routes(&table, "tttx") {
            let forest = result.unwrap_or_else(|e| panic!("{route}: {e}"));
            let view = forest.view();
            let [root] = view.roots() else {
                panic!("one root")
            };
            let positions = view
                .best_children(*root)
                .iter()
                .map(|&id| {
                    let span = view.span(id);
                    span.start..span.end
                })
                .collect::<Vec<_>>();
            assert_eq!(positions, [0..1, 3..4], "{route}");
        }
    }
}

fn check_required_self_shift(grammar: &adze_ir::Grammar, valid: &str, incomplete: &str) {
    let sets = FirstFollowSets::compute(grammar).unwrap();
    for table in [
        build_lr1_automaton(grammar, &sets).unwrap(),
        build_lr1_automaton_v2(grammar, &sets).unwrap(),
    ] {
        // Independent evidence from the raw, pre-remap LR item sets.
        let t = token(&table, "t");
        let column = table.symbol_to_index[&t];
        let after_t = table.goto_table[usize::from(table.initial_state.0)][column];
        assert_ne!(after_t, table.initial_state);
        assert_eq!(table.goto_table[usize::from(after_t.0)][column], after_t);
        let direct = table.clone().remap_goto_to_direct_symbol_id();
        let mapped = direct.clone().remap_goto_to_nonterminal_map();
        for layout in [table, direct, mapped] {
            for (route, result) in routes(&layout, valid) {
                let forest = result.unwrap_or_else(|e| panic!("{route} {valid}: {e}"));
                let view = forest.view();
                let [root] = view.roots() else {
                    panic!("one root")
                };
                assert_eq!(view.kind(*root), u32::from(layout.start_symbol.0));
                let span = view.span(*root);
                assert_eq!(span.start..span.end, 0..valid.len() as u32);
                let mut pending = vec![*root];
                let mut leaves = Vec::new();
                while let Some(node) = pending.pop() {
                    let meta = view.error_meta(node);
                    assert!(!meta.is_error && !meta.missing);
                    let children = view.best_children(node);
                    if children.is_empty() {
                        let span = view.span(node);
                        // A rule that read nothing has no tokens to compare.
                        if span.start < span.end {
                            leaves.push((view.kind(node), span.start..span.end));
                        }
                    } else {
                        pending.extend(children.iter().rev());
                    }
                }
                assert_eq!(
                    leaves,
                    (0..valid.len())
                        .map(|i| (
                            u32::from(token(&layout, &valid[i..i + 1]).0),
                            i as u32..i as u32 + 1
                        ))
                        .collect::<Vec<_>>(),
                    "{route} {valid}"
                );
            }
            for (route, result) in routes(&layout, incomplete) {
                let Err(GlrError::UnexpectedToken(error)) = result else {
                    panic!("{route} must reject {incomplete}")
                };
                assert_eq!(error.byte_end, incomplete.len());
                assert!(error.byte_start >= incomplete.len() - 1);
            }
            // Fixed tokens report the original unexpected token. With
            // streaming recovery or an early EOF the driver can insert
            // both missing terminals instead.
            for (route, result) in routes(&layout, "tz").into_iter().take(2) {
                let Err(GlrError::UnexpectedToken(error)) = result else {
                    panic!("{route}: expected refusal")
                };
                assert_eq!(error.byte_start..error.byte_end, 1..2);
                assert_eq!(error.found, Some(token(&layout, "z")));
                assert_eq!(error.expected, [t, token(&layout, "y")]);
            }
        }
    }
}

#[test]
fn a_later_empty_first_does_not_erase_a_required_shift() {
    let grammar = GrammarBuilder::new("late_dead")
        .token("t", "t")
        .token("x", "x")
        .token("y", "y")
        .token("z", "z")
        .extra("t")
        .rule("root", vec!["s", "x"])
        .rule("s", vec!["t", "s", "after", "dead"])
        .rule("s", vec!["t", "y"])
        .rule("after", vec!["x"])
        .rule("dead", vec!["dead"])
        .start("root")
        .build();
    check_required_self_shift(&grammar, "tyx", "ttyx");
}

#[test]
fn precedence_at_a_later_state_does_not_erase_a_required_shift() {
    use adze_ir::Associativity::Left;
    let grammar = GrammarBuilder::new("later_precedence")
        .token("t", "t")
        .token("y", "y")
        .token("z", "z")
        .extra("t")
        .rule("root", vec!["s", "t"])
        .rule_with_precedence("s", vec!["t", "s", "pad", "t"], 2, Left)
        .rule_with_precedence("s", vec!["t", "y"], 3, Left)
        .rule_with_precedence("pad", vec![], 1, Left)
        .start("root")
        .build();
    // `ttytt` reads the first rule around the second, with an empty `pad`.
    // `ttyt` lacks only its last `t`, which recovery may insert.
    check_required_self_shift(&grammar, "tyt", "ttt");
    check_required_self_shift(&grammar, "ttytt", "ttt");
}
