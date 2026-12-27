//! Use real LR item sets so required recursive shifts and automatic
//! extra shifts both appear as same-state actions on the same token.
use adze_glr_core::{
    Driver, FirstFollowSets, Forest, LexMode, ParseTable, build_lr1_automaton, driver::GlrError,
    lib_v2::build_lr1_automaton_v2, ts_lexer::NextToken,
};
use adze_ir::{SymbolId, builder::GrammarBuilder};

fn tables() -> [ParseTable; 2] {
    let grammar = GrammarBuilder::new("recursive_extra")
        .token("t", "t")
        .token("x", "x")
        .token("y", "y")
        .extra("t")
        .rule("s", vec!["t", "s", "x"])
        .rule("s", vec!["y"])
        .start("s")
        .build();
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    [
        build_lr1_automaton(&grammar, &sets).unwrap(),
        build_lr1_automaton_v2(&grammar, &sets).unwrap(),
    ]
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
            for (source, expected) in [("x", vec![t, y]), ("tttyy", vec![x])] {
                let [(route, result), ..] = routes(&table, source);
                let Err(GlrError::UnexpectedToken(error)) = result else {
                    panic!("{source} {route}: expected a structured refusal");
                };
                assert_eq!(
                    error.byte_start..error.byte_end,
                    source.len() - 1..source.len()
                );
                assert_eq!(
                    error.expected, expected,
                    "{source} {route} mirrored={mirror}"
                );
            }
        }
    }
}
