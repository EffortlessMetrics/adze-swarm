//! Compare the experimental fixed-token adapter with an independent fresh
//! parse after each edit. These are not generated document or speed claims.

use adze::{
    glr_incremental::{ForestNode, GLREdit, GLRToken, IncrementalGLRParser},
    glr_lexer::GLRLexer,
};
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, builder::GrammarBuilder};
use std::sync::Arc;

fn arithmetic() -> Grammar {
    GrammarBuilder::new("arithmetic")
        .token("N", r"/[0-9]+/")
        .token("+", "+")
        .token("-", "-")
        .rule("source_file", vec!["source_file", "+", "N"])
        .rule("source_file", vec!["source_file", "-", "N"])
        .rule("source_file", vec!["N"])
        .start("source_file")
        .build()
}

fn parser(g: &Grammar) -> IncrementalGLRParser {
    let table = build_lr1_automaton(g, &FirstFollowSets::compute(g).unwrap()).unwrap();
    IncrementalGLRParser::new(g.clone(), table)
}

fn lex(g: &Grammar, input: &str) -> Vec<GLRToken> {
    let mut lexer = GLRLexer::new(g, input.to_owned()).unwrap();
    let tokens = lexer.tokenize_all();
    assert_eq!(lexer.invalid_span(), None);
    tokens
        .into_iter()
        .map(|t| GLRToken {
            symbol: t.symbol_id,
            text: t.text.into_bytes(),
            start_byte: t.byte_offset,
            end_byte: t.byte_offset + t.byte_length,
        })
        .collect()
}

fn change(
    old: &[GLRToken],
    forest: &Arc<ForestNode>,
    at: usize,
    replacement: Option<&GLRToken>,
) -> GLREdit {
    GLREdit {
        old_range: old[at].start_byte..old[at].end_byte,
        new_text: replacement.map(|t| t.text.clone()).unwrap_or_default(),
        old_token_range: at..at + 1,
        new_tokens: replacement.into_iter().cloned().collect(),
        old_tokens: old.to_vec(),
        old_forest: Some(Arc::clone(forest)),
    }
}

fn check(g: &Grammar, forest: &ForestNode, tokens: &[GLRToken]) {
    let expected = parser(g).parse_incremental(tokens, &[]).unwrap();
    // Also compare the stored subtree, all forks and their ranges. A spliced
    // parent can look valid while a child still points into the old input.
    assert_eq!(format!("{forest:?}"), format!("{expected:?}"));

    // Check the terminal stream against the lexer independently of both parses.
    assert_eq!(forest.token_range, 0..tokens.len());
    assert_eq!(
        forest.byte_range,
        tokens[0].start_byte..tokens.last().unwrap().end_byte
    );
    assert!(!forest.alternatives.is_empty());
    for alt in &forest.alternatives {
        let mut leaves = Vec::new();
        let mut stack: Vec<_> = alt.children.iter().rev().collect();
        while let Some(node) = stack.pop() {
            let children = &node.alternatives[0].children;
            if children.is_empty() {
                leaves.push((
                    node.symbol,
                    node.token_range.clone(),
                    node.byte_range.clone(),
                ));
            } else {
                stack.extend(children.iter().rev());
            }
        }
        let wanted: Vec<_> = tokens
            .iter()
            .enumerate()
            .map(|(i, t)| (t.symbol, i..i + 1, t.start_byte..t.end_byte))
            .collect();
        assert_eq!(leaves, wanted);
    }
}

#[test]
fn deletion_rebases_tokens_at_each_position() {
    let g = GrammarBuilder::new("sequence")
        .token("A", "a")
        .rule("source_file", vec!["source_file", "A"])
        .rule("source_file", vec!["A"])
        .start("source_file")
        .build();
    for at in 0..5 {
        let mut p = parser(&g);
        let mut source = "a a a a a".to_owned();
        let old = lex(&g, &source);
        let before = p.parse_incremental(&old, &[]).unwrap();
        let edit = change(&old, &before, at, None);
        source.replace_range(edit.old_range.clone(), "");
        let new = lex(&g, &source);
        let after = p.parse_incremental(&new, &[edit]).unwrap();
        check(&g, &after, &new);
        let status = p.last_parse_status();
        // Every token before the deleted one keeps its place.
        assert_eq!(status.reused_node_count, at);
        assert_eq!(status.full_reparse_fallback, at == 0);
        check(&g, &before, &old);
    }
}

#[test]
fn replacements_match_fresh_across_width_and_symbol_changes() {
    let g = arithmetic();
    for (at, replacement) in [
        (0, "999"),
        (2, "999"),
        (4, "999"),
        (1, "-"),
        (2, "5"),
        (4, "3"),
    ] {
        let mut p = parser(&g);
        let mut source = "1 + 2 + 3".to_owned();
        let old = lex(&g, &source);
        let before = p.parse_incremental(&old, &[]).unwrap();
        source.replace_range(old[at].start_byte..old[at].end_byte, replacement);
        let new = lex(&g, &source);
        let edit = change(&old, &before, at, Some(&new[at]));
        let range = edit.old_range.clone();
        let after = p.parse_incremental(&new, &[edit]).unwrap();
        check(&g, &after, &new);
        let status = p.last_parse_status();
        assert_eq!(status.invalidated_ranges, vec![range]);
        let reuse = matches!(replacement, "5" | "3");
        assert_eq!(Arc::ptr_eq(&before, &after), reuse);
        // Another layout keeps only the tokens before the replaced one.
        let kept = if reuse { new.len() } else { at };
        assert_eq!(status.reused_node_count, kept);
        assert_eq!(status.full_reparse_fallback, kept == 0);
        assert_eq!(status.fallback_reason.is_some(), kept == 0);
    }
}

#[test]
fn moved_tokens_invalidate_an_equal_length_snapshot() {
    let g = arithmetic();
    let mut p = parser(&g);
    let old = lex(&g, "1 + 2");
    let before = p.parse_incremental(&old, &[]).unwrap();
    let new = lex(&g, "1+  2");
    let mut edit = change(&old, &before, 1, Some(&new[1]));
    edit.old_range = 1..3;
    edit.new_text = b"+ ".to_vec();
    let after = p.parse_incremental(&new, &[edit]).unwrap();
    check(&g, &after, &new);
    // Only the first number is still where it was.
    assert_eq!(p.last_parse_status().reused_node_count, 1);
}

#[test]
fn a_failed_edit_cannot_return_or_reuse_a_stale_success() {
    let g = arithmetic();
    let mut p = parser(&g);
    let old = lex(&g, "1+2");
    // Invalid text is refused before any work. A syntax error at the third
    // token still kept the first two.
    for (mut bad, kept) in [(old.clone(), 0), (lex(&g, "1++"), 2)] {
        let before = p.parse_incremental(&old, &[]).unwrap();
        if bad[2].symbol == old[2].symbol {
            bad[2].text = vec![0xff];
        }
        let edit = change(&old, &before, 2, Some(&bad[2]));
        let error = parser(&g).parse_incremental(&bad, &[]).unwrap_err();
        assert_eq!(p.parse_incremental(&bad, &[edit]).unwrap_err(), error);
        let status = p.last_parse_status();
        assert_eq!(
            status.invalidated_ranges,
            std::iter::once(2..3).collect::<Vec<_>>()
        );
        assert_eq!(status.full_reparse_fallback, kept == 0);
        assert_eq!(status.reused_node_count, kept);

        let mut retry = change(&old, &before, 2, Some(&old[2]));
        retry.old_forest = None;
        let recovered = p.parse_incremental(&old, &[retry]).unwrap();
        check(&g, &recovered, &old);
        assert_eq!(
            p.last_parse_status().fallback_reason,
            Some("missing_old_forest")
        );
    }
}

#[test]
fn an_external_forest_cannot_authorize_reuse() {
    let g = arithmetic();
    let tokens = lex(&g, "1+2");
    let foreign = parser(&g).parse_incremental(&lex(&g, "1-2"), &[]).unwrap();
    let edit = change(&tokens, &foreign, 2, Some(&tokens[2]));
    let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
    let mut p = IncrementalGLRParser::new_with_forest(g.clone(), table, Some(Arc::clone(&foreign)));
    for _ in 0..2 {
        let after = p
            .parse_incremental(&tokens, std::slice::from_ref(&edit))
            .unwrap();
        check(&g, &after, &tokens);
        assert!(p.last_parse_status().full_reparse_fallback);
        assert_eq!(p.last_parse_status().reused_node_count, 0);
    }
}

#[test]
fn multiple_edits_account_for_all_ranges_and_preserve_ambiguity() {
    let g = GrammarBuilder::new("ambiguous")
        .token("N", r"/[0-9]+/")
        .token("+", "+")
        .rule("source_file", vec!["source_file", "+", "source_file"])
        .rule("source_file", vec!["N"])
        .start("source_file")
        .build();
    let mut p = parser(&g);
    let old = lex(&g, " 1+2+3");
    let before = p.parse_incremental(&old, &[]).unwrap();
    assert!(before.alternatives.len() > 1);
    let same = lex(&g, " 8+2+9");
    let edits = [
        change(&old, &before, 0, Some(&same[0])),
        change(&old, &before, 4, Some(&same[4])),
    ];
    let reused = p.parse_incremental(&same, &edits).unwrap();
    check(&g, &reused, &same);
    assert!(Arc::ptr_eq(&before, &reused));
    assert_eq!(p.last_parse_status().invalidated_ranges, vec![1..2, 5..6]);

    let wider = lex(&g, " 7+2+123");
    let edits = [
        change(&same, &reused, 0, Some(&wider[0])),
        change(&same, &reused, 4, Some(&wider[4])),
    ];
    let rebuilt = p.parse_incremental(&wider, &edits).unwrap();
    check(&g, &rebuilt, &wider);
    assert_eq!(p.last_parse_status().reused_node_count, 4);
    assert_eq!(p.last_parse_status().invalidated_ranges, vec![1..2, 5..6]);

    p.parse_incremental(&old, &[]).unwrap();
    assert!(p.last_parse_status().invalidated_ranges.is_empty());
    assert!(!p.last_parse_status().full_reparse_fallback);
    assert_eq!(p.last_parse_status().reused_node_count, 0);
}

#[test]
fn invalid_token_layout_cannot_be_cached() {
    let g = arithmetic();
    let tokens = lex(&g, "1+2");
    let mut p = parser(&g);
    for (start, end) in [(1, 2), (2, 2), (usize::MAX, 0)] {
        let before = p.parse_incremental(&tokens, &[]).unwrap();
        let mut invalid = tokens.clone();
        invalid[2].start_byte = start;
        invalid[2].end_byte = end;
        let edit = change(&tokens, &before, 2, Some(&invalid[2]));
        let err = p.parse_incremental(&invalid, &[edit]).unwrap_err();
        assert!(err.contains("Invalid token range"), "{err}");
        assert!(p.last_parse_status().full_reparse_fallback);
        assert_eq!(p.last_parse_status().reused_node_count, 0);
    }
}

#[test]
fn zero_width_terminals_still_have_distinct_token_indices() {
    let g = arithmetic();
    let mut p = parser(&g);
    // A fixed token may be synthetic (for example, an implicit operator).
    let mut old = lex(&g, "1+2");
    old[1].text.clear();
    old[1].end_byte = 1;
    old[2].start_byte = 1;
    old[2].end_byte = 2;
    let before = p.parse_incremental(&old, &[]).unwrap();
    check(&g, &before, &old);
    let mut new = old.clone();
    new[2].text = b"3".to_vec();
    let edit = change(&old, &before, 2, Some(&new[2]));
    let after = p.parse_incremental(&new, &[edit]).unwrap();
    check(&g, &after, &new);
    assert!(Arc::ptr_eq(&before, &after));
}

#[test]
fn empty_reductions_do_not_consume_the_adjacent_zero_width_token() {
    let g = GrammarBuilder::new("nullable")
        .token("N", r"/[0-9]+/")
        .token("+", "+")
        .rule(
            "source_file",
            vec!["gap", "N", "gap", "+", "gap", "N", "gap"],
        )
        .rule("gap", vec![])
        .start("source_file")
        .build();
    let mut old = lex(&g, "1+2");
    // The two internal empty reductions share a byte position with the
    // implicit terminal. Only that terminal occupies a token slot.
    old[1].text.clear();
    old[1].end_byte = 1;
    old[2].start_byte = 1;
    old[2].end_byte = 2;
    let mut p = parser(&g);
    let before = p.parse_incremental(&old, &[]).unwrap();
    let mut new = old.clone();
    new[2].text = b"3".to_vec();
    let edit = change(&old, &before, 2, Some(&new[2]));
    let after = p.parse_incremental(&new, &[edit]).unwrap();
    let expected = parser(&g).parse_incremental(&new, &[]).unwrap();
    assert_eq!(format!("{after:?}"), format!("{expected:?}"));
    let mut pending = vec![after.as_ref()];
    let mut ranges = Vec::new();
    while let Some(node) = pending.pop() {
        let children = &node.alternatives[0].children;
        if children.is_empty() {
            ranges.push((node.byte_range.clone(), node.token_range.clone()));
        }
        pending.extend(children.iter().rev().map(Arc::as_ref));
    }
    assert_eq!(
        ranges,
        [
            (0..0, 0..0),
            (0..1, 0..1),
            (1..1, 1..1),
            (1..1, 1..2),
            (1..1, 2..2),
            (1..2, 2..3),
            (2..2, 3..3),
        ]
    );
    assert!(Arc::ptr_eq(&before, &after), "{:?}", p.last_parse_status());
    assert_eq!(p.last_parse_status().reused_node_count, 3);
    assert!(!p.last_parse_status().full_reparse_fallback);
}

/// Delete the whole text and type it again, with a grammar that accepts an empty
/// text and one that does not.
#[test]
fn an_empty_text_is_reparsed_like_any_other() {
    let list = GrammarBuilder::new("list")
        .token("N", r"/[0-9]+/")
        .rule("source_file", vec!["source_file", "N"])
        .rule("source_file", vec![])
        .start("source_file")
        .build();
    for (g, text, accepts_empty) in [(list, "1 2 3", true), (arithmetic(), "1+2", false)] {
        let mut p = parser(&g);
        let full = lex(&g, text);
        let whole = |old: &[GLRToken], new: &[GLRToken], text: &str, forest: &Arc<ForestNode>| {
            let end = old.last().map_or(0, |token| token.end_byte);
            GLREdit {
                old_range: 0..end,
                new_text: text.into(),
                old_token_range: 0..old.len(),
                new_tokens: new.to_vec(),
                old_tokens: old.to_vec(),
                old_forest: Some(Arc::clone(forest)),
            }
        };
        let fresh = parser(&g).parse_incremental(&full, &[]);
        let expected = format!("{:?}", fresh.unwrap());
        let mut before = p.parse_incremental(&full, &[]).unwrap();
        assert_eq!(format!("{before:?}"), expected);
        assert_eq!(before.token_range, 0..full.len());
        for _ in 0..2 {
            let fresh = parser(&g).parse_incremental(&[], &[]);
            assert_eq!(fresh.is_ok(), accepts_empty, "{}", g.name);
            let empty = p.parse_incremental(&[], &[whole(&full, &[], "", &before)]);
            assert_eq!(format!("{empty:?}"), format!("{fresh:?}"), "{}", g.name);
            assert_eq!(p.last_parse_status().reused_node_count, 0, "{}", g.name);
            if let Ok(empty) = empty {
                assert_eq!((&empty.byte_range, &empty.token_range), (&(0..0), &(0..0)));
                // Nothing changes when an empty text is parsed again.
                let again = p.parse_incremental(&[], &[whole(&[], &[], "", &empty)]);
                assert_eq!(format!("{again:?}"), format!("{fresh:?}"));
                before = p
                    .parse_incremental(&full, &[whole(&[], &full, text, &empty)])
                    .unwrap();
            } else {
                // The last forest still describes the text before the deletion.
                before = p.parse_incremental(&full, &[]).unwrap();
            }
            assert_eq!(format!("{before:?}"), expected);
        }
    }
}

/// Type into a list long enough to thin out the saved parser states, and into
/// an ambiguous sum. Each result must equal a parse by a new parser.
#[test]
fn many_edits_match_fresh_parses() {
    let ambiguous = GrammarBuilder::new("ambiguous")
        .token("N", r"/[0-9]+/")
        .token("+", "+")
        .token("-", "-")
        .rule("source_file", vec!["source_file", "+", "source_file"])
        .rule("source_file", vec!["source_file", "-", "source_file"])
        .rule("source_file", vec!["N"])
        .start("source_file")
        .build();
    let nested = GrammarBuilder::new("right")
        .token("N", r"/[0-9]+/")
        .token("+", "+")
        .token("-", "-")
        .rule("source_file", vec!["N", "+", "source_file"])
        .rule("source_file", vec!["N", "-", "source_file"])
        .rule("source_file", vec!["N"])
        .start("source_file")
        .build();
    for (g, terms) in [(arithmetic(), 40), (ambiguous, 4), (nested, 40)] {
        let mut random = 0x2545_f491_4f6c_dd1du64;
        let mut below = |limit: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random >> 16) as usize % limit
        };
        let mut p = parser(&g);
        let mut source = vec!["1"; terms].join(" + ");
        let mut old = lex(&g, &source);
        let mut forest = p.parse_incremental(&old, &[]).unwrap();
        let (mut resumed, mut failed) = (0, 0);
        for _ in 0..150 {
            let at = below(source.len() + 1);
            let end = (at + below(3)).min(source.len());
            let text = ["", "7", "42", " ", "+", "-", " - 3", "5 + "][below(8)];
            let mut edited = source.clone();
            edited.replace_range(at..end, text);
            let new = lex(&g, &edited);
            // The sum's alternatives grow quickly with each further term.
            if new.is_empty() || (terms < 10 && new.len() > 11) {
                continue;
            }
            let edit = GLREdit {
                old_range: at..end,
                new_text: text.into(),
                old_token_range: 0..0,
                new_tokens: vec![],
                old_tokens: vec![],
                old_forest: Some(Arc::clone(&forest)),
            };
            let fresh = parser(&g).parse_incremental(&new, &[]);
            match (p.parse_incremental(&new, &[edit]), fresh) {
                (Ok(after), Ok(expected)) => {
                    assert_eq!(format!("{after:?}"), format!("{expected:?}"), "{edited}");
                    let status = p.last_parse_status();
                    resumed += usize::from((1..new.len()).contains(&status.reused_node_count));
                    (source, old, forest) = (edited, new, after);
                }
                (Err(error), Err(expected)) => {
                    failed += 1;
                    assert_eq!(error, expected, "{edited}");
                    forest = p.parse_incremental(&old, &[]).unwrap();
                }
                (after, expected) => {
                    panic!("{edited}: {} but {}", after.is_ok(), expected.is_ok())
                }
            }
        }
        assert!(resumed > 10, "{}: {resumed} resumed", g.name);
        assert!(failed > 0, "{}: no failed edit", g.name);
    }
}
