//! Comprehensive tests for the streaming lexer / token processing in GLR core.
//!
//! Covers: NextToken creation, LexMode properties, parse_streaming with mock lexers,
//! parse_tokens with various token sequences, position tracking, edge cases
//! (empty input, UTF-8, large input), error handling, and candidate selection.
//!
//! Note: These tests use manually constructed parse tables that don't satisfy
//! all strict invariants (e.g., EOF/END parity). They are only compiled when
//! the `strict-invariants` feature is disabled.

#![cfg(not(feature = "strict-invariants"))]

use adze_glr_core::driver::GlrError;
use adze_glr_core::ts_lexer::NextToken;
use adze_glr_core::{
    Action, Driver, Forest, GotoIndexing, LexMode, ParseRule, ParseTable, SymbolMetadata,
};
use adze_ir::{Grammar, RuleId, StateId, SymbolId};
use std::collections::BTreeMap;

// ─── Helpers ─────────────────────────────────────────────────────────

const INV: StateId = StateId(65535);

fn default_sym_meta(count: usize) -> Vec<SymbolMetadata> {
    vec![
        SymbolMetadata {
            name: String::new(),
            is_visible: false,
            is_named: false,
            is_supertype: false,
            is_terminal: false,
            is_extra: false,
            is_fragile: false,
            symbol_id: SymbolId(0),
        };
        count
    ]
}

/// Build a hand-crafted ParseTable from raw action/goto matrices.
fn make_table(
    states: Vec<Vec<Vec<Action>>>,
    gotos: Vec<Vec<StateId>>,
    rules: Vec<ParseRule>,
    start: SymbolId,
    eof: SymbolId,
    terminal_count: usize,
) -> ParseTable {
    let symbol_count = states.first().map(|s| s.len()).unwrap_or(0);
    let state_count = states.len();

    let mut symbol_to_index = BTreeMap::new();
    for i in 0..symbol_count {
        symbol_to_index.insert(SymbolId(i as u16), i);
    }

    let mut nonterminal_to_index = BTreeMap::new();
    for i in 0..gotos.first().map(|g| g.len()).unwrap_or(0) {
        for row in &gotos {
            if row[i] != INV {
                nonterminal_to_index.insert(SymbolId(i as u16), i);
                break;
            }
        }
    }

    let rule_count = rules.len();

    ParseTable {
        action_table: states,
        goto_table: gotos,
        rules,
        state_count,
        symbol_count,
        symbol_to_index,
        index_to_symbol: (0..terminal_count as u16).map(SymbolId).collect(),
        nonterminal_to_index,
        eof_symbol: eof,
        start_symbol: start,
        grammar: Grammar::new("test".to_string()),
        symbol_metadata: default_sym_meta(symbol_count),
        initial_state: StateId(0),
        token_count: terminal_count,
        external_token_count: 0,
        lex_modes: vec![
            LexMode {
                lex_state: 0,
                external_lex_state: 0,
            };
            state_count
        ],
        extras: vec![],
        dynamic_prec_by_rule: vec![0; rule_count.max(1)],
        rule_assoc_by_rule: vec![0; rule_count.max(1)],
        alias_sequences: vec![],
        field_names: vec![],
        goto_indexing: GotoIndexing::NonterminalMap,
        field_map: BTreeMap::new(),
        external_scanner_states: vec![],
    }
}

/// Grammar: S → a   (single terminal)
/// Symbols: 0=EOF  1=a  2=S
fn single_token_table() -> ParseTable {
    let eof = SymbolId(0);
    let s = SymbolId(2);
    let rules = vec![ParseRule { lhs: s, rhs_len: 1 }];
    let actions = vec![
        vec![vec![], vec![Action::Shift(StateId(1))], vec![]],
        vec![vec![Action::Reduce(RuleId(0))], vec![], vec![]],
        vec![vec![Action::Accept], vec![], vec![]],
    ];
    let gotos = vec![
        vec![INV, INV, StateId(2)],
        vec![INV, INV, INV],
        vec![INV, INV, INV],
    ];
    make_table(actions, gotos, rules, s, eof, 2)
}

/// Grammar: S → a b   (two terminals)
/// Symbols: 0=EOF  1=a  2=b  3=S
fn two_token_table() -> ParseTable {
    let eof = SymbolId(0);
    let s = SymbolId(3);
    let rules = vec![ParseRule { lhs: s, rhs_len: 2 }];
    let actions = vec![
        vec![vec![], vec![Action::Shift(StateId(1))], vec![], vec![]],
        vec![vec![], vec![], vec![Action::Shift(StateId(2))], vec![]],
        vec![vec![Action::Reduce(RuleId(0))], vec![], vec![], vec![]],
        vec![vec![Action::Accept], vec![], vec![], vec![]],
    ];
    let gotos = vec![
        vec![INV, INV, INV, StateId(3)],
        vec![INV, INV, INV, INV],
        vec![INV, INV, INV, INV],
        vec![INV, INV, INV, INV],
    ];
    make_table(actions, gotos, rules, s, eof, 3)
}

/// Grammar: S → a b c   (three terminals)
/// Symbols: 0=EOF  1=a  2=b  3=c  4=S
fn three_token_table() -> ParseTable {
    let eof = SymbolId(0);
    let s = SymbolId(4);
    let rules = vec![ParseRule { lhs: s, rhs_len: 3 }];
    let actions = vec![
        vec![
            vec![],
            vec![Action::Shift(StateId(1))],
            vec![],
            vec![],
            vec![],
        ],
        vec![
            vec![],
            vec![],
            vec![Action::Shift(StateId(2))],
            vec![],
            vec![],
        ],
        vec![
            vec![],
            vec![],
            vec![],
            vec![Action::Shift(StateId(3))],
            vec![],
        ],
        vec![
            vec![Action::Reduce(RuleId(0))],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
        vec![vec![Action::Accept], vec![], vec![], vec![], vec![]],
    ];
    let gotos = vec![
        vec![INV, INV, INV, INV, StateId(4)],
        vec![INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV],
    ];
    make_table(actions, gotos, rules, s, eof, 4)
}

fn parse_tokens(table: &ParseTable, tokens: &[(u32, u32, u32)]) -> Result<Forest, GlrError> {
    let mut driver = Driver::new(table);
    driver.parse_tokens(tokens.iter().copied())
}

type NoExtScanner = fn(&str, usize, &[bool], LexMode) -> Option<NextToken>;

fn parse_streaming_with<L>(table: &ParseTable, input: &str, lexer: L) -> Result<Forest, GlrError>
where
    L: FnMut(&str, usize, LexMode) -> Option<NextToken>,
{
    let mut driver = Driver::new(table);
    driver.parse_streaming(input, lexer, None::<NoExtScanner>)
}

#[test]
fn batch_insertion_preserves_the_unconsumed_token() {
    // S -> a b c, input ac. Repairing 'b' must not discard the real 'c'.
    let forest = parse_tokens(&three_token_table(), &[(1, 0, 1), (3, 1, 2)])
        .expect("insert the missing middle terminal");
    let view = forest.view();
    let [first, missing, real] = view.best_children(view.roots()[0]) else {
        panic!("the repaired rule has three children");
    };
    assert_eq!(forest.reduction_rule(view.roots()[0]), Some(RuleId(0)));
    assert_eq!(forest.reduction_rule(*missing), None);
    assert_eq!(view.kind(*first), 1);
    assert_eq!(view.span(*first).start..view.span(*first).end, 0..1);
    assert_eq!(view.kind(*missing), 2);
    assert_eq!(view.span(*missing).start..view.span(*missing).end, 1..1);
    assert!(view.error_meta(*missing).missing);
    assert_eq!(view.kind(*real), 3);
    assert_eq!(view.span(*real).start..view.span(*real).end, 1..2);
    assert!(!view.error_meta(*real).missing);
}

#[test]
fn forked_shifts_work_for_real_and_missing_tokens() {
    let mut table = two_token_table();
    for state in [0, 1] {
        let cell = &mut table.action_table[state][state + 1];
        *cell = vec![Action::Fork(vec![
            Action::Error,
            Action::Fork(cell.clone()),
        ])];
    }
    let batch =
        parse_tokens(&table, &[(1, 0, 1), (0, 1, 1)]).expect("insert the forked b before EOF");
    let stream = parse_streaming_with(&table, "a", single_byte_lexer)
        .expect("shift a and insert b via forks");
    for forest in [batch, stream] {
        let view = forest.view();
        let [real, missing] = view.best_children(view.roots()[0]) else {
            panic!("expected a real token and a missing one");
        };
        assert_eq!(view.kind(*real), 1);
        assert!(!view.error_meta(*real).missing);
        assert_eq!(view.span(*real).start..view.span(*real).end, 0..1);
        assert_eq!(view.kind(*missing), 2);
        assert!(view.error_meta(*missing).missing);
        assert_eq!(view.span(*missing).start..view.span(*missing).end, 1..1);
    }
}

#[test]
fn a_failed_insertion_does_not_swallow_the_next_real_token() {
    let table = two_token_table();
    let forest = parse_streaming_with(&table, "aλb", |input, pos, _| {
        let ch = input.get(pos..)?.chars().next()?;
        Some(NextToken {
            kind: match ch {
                'a' => 1,
                'b' => 2,
                _ => 99,
            },
            start: pos as u32,
            end: (pos + ch.len_utf8()) as u32,
        })
    })
    .expect("skip only the invalid character");
    let view = forest.view();
    let [a, error, b] = view.best_children(view.roots()[0]) else {
        panic!("expected the two real tokens around one error");
    };
    assert_eq!(forest.reduction_rule(view.roots()[0]), Some(RuleId(0)));
    for &leaf in [a, error, b] {
        assert_eq!(forest.reduction_rule(leaf), None);
    }
    assert_eq!(view.kind(*a), 1);
    assert!(view.error_meta(*error).is_error);
    assert_eq!(view.span(*error).start..view.span(*error).end, 1..3);
    assert_eq!(view.kind(*b), 2);
    assert!(!view.error_meta(*b).missing);
    assert_eq!(view.span(*b).start..view.span(*b).end, 3..4);
    #[cfg(any(feature = "test-api", feature = "test_helpers"))]
    assert_eq!(forest.debug_error_stats(), (true, 0, 1));
}

#[test]
fn relex_after_insertion_cannot_reclaim_already_skipped_extras() {
    let mut table = two_token_table();
    table.lex_modes[1].lex_state = 1;
    let mut calls = Vec::new();
    let forest = parse_streaming_with(&table, "  b", |input, pos, mode| {
        calls.push((pos, mode.lex_state));
        // The initial mode skips spaces. After inserting a, the new mode
        // would include them in b if the driver rewound to the old cursor.
        let start = if mode.lex_state == 0 {
            input.len() - input[pos..].trim_start().len()
        } else {
            pos
        };
        Some(NextToken {
            kind: 2,
            start: start as u32,
            end: 3,
        })
    })
    .expect("insert the missing a before b");
    assert_eq!(calls, [(0, 0), (2, 1)]);
    let view = forest.view();
    let root = view.roots()[0];
    let [missing, real] = view.best_children(root) else {
        panic!("expected missing a and real b");
    };
    assert_eq!(view.span(root).start..view.span(root).end, 2..3);
    assert!(view.error_meta(*missing).missing);
    assert_eq!(view.span(*missing).start..view.span(*missing).end, 2..2);
    assert_eq!(view.span(*real).start..view.span(*real).end, 2..3);
}

#[test]
fn a_zero_width_marker_after_insertion_leaves_the_next_token_intact() {
    let mut table = three_token_table();
    table.lex_modes[1].lex_state = 1;
    table.lex_modes[2].lex_state = 2;
    let mut calls = Vec::new();
    let forest = parse_streaming_with(&table, "  c", |input, pos, mode| {
        calls.push((pos, mode.lex_state));
        let start = (input.len() - input[pos..].trim_start().len()) as u32;
        let marker = mode.lex_state == 1;
        Some(NextToken {
            kind: if marker { 2 } else { 3 },
            start,
            end: if marker { start } else { start + 1 },
        })
    })
    .expect("insert a, shift the marker, then consume c");
    assert_eq!(calls, [(0, 0), (2, 1), (2, 2)]);
    let view = forest.view();
    let [missing, marker, real] = view.best_children(view.roots()[0]) else {
        panic!("expected missing a, marker, c");
    };
    assert!(view.error_meta(*missing).missing);
    assert!(!view.error_meta(*marker).missing);
    assert_eq!(view.span(*marker).start..view.span(*marker).end, 2..2);
    assert!(!view.error_meta(*real).missing);
    assert_eq!(view.span(*real).start..view.span(*real).end, 2..3);
    #[cfg(any(feature = "test-api", feature = "test_helpers"))]
    assert_eq!(forest.debug_error_stats(), (false, 1, 1));
}

#[test]
fn reanchoring_a_repair_after_extras_resets_the_zero_width_budget() {
    let mut table = three_token_table();
    // Exhaust the marker budget at byte 0, then request a repair at byte 2.
    // The new mode must still be able to shift a marker before the real c.
    table.rules[0].rhs_len = 1024 + 3;
    table.action_table[0][2] = vec![Action::Shift(StateId(0))];
    table.action_table[2][1] = vec![Action::Shift(StateId(2))];
    table.lex_modes[1].lex_state = 1;
    table.lex_modes[2].lex_state = 2;
    let mut before = 0;
    let mut after = 0;
    let forest = parse_streaming_with(&table, "  c", |_, pos, mode| {
        let (kind, start, end) = match mode.lex_state {
            0 => {
                assert_eq!(pos, 0);
                before += 1;
                (if before == 1024 { 1 } else { 2 }, 0, 0)
            }
            1 => (3, 2, 3),
            _ => {
                assert_eq!(pos, 2);
                after += 1;
                if after == 1 { (1, 2, 2) } else { (3, 2, 3) }
            }
        };
        Some(NextToken { kind, start, end })
    })
    .expect("the zero-width shift limit is per byte");
    assert_eq!((before, after), (1024, 2));
    let view = forest.view();
    let children = view.best_children(view.roots()[0]);
    assert_eq!(children.len(), 1027);
    assert!(view.error_meta(children[1024]).missing);
    assert!(!view.error_meta(children[1025]).missing);
    assert_eq!(
        view.span(children[1026]).start..view.span(children[1026]).end,
        2..3
    );
}

#[test]
fn repeated_zero_width_markers_stop_without_consuming_the_input() {
    let mut table = single_token_table();
    table.action_table[0][1] = vec![Action::Shift(StateId(0))];
    let mut calls = 0;
    let result = parse_streaming_with(&table, "é", |_, pos, _| {
        assert_eq!(pos, 0);
        calls += 1;
        assert!(calls < 2048, "a repeating marker must be bounded");
        Some(NextToken {
            kind: 1,
            start: 0,
            end: 0,
        })
    });
    assert!(matches!(result, Err(GlrError::Lex(message)) if message.contains("zero-width")));
}

#[test]
fn streaming_eof_must_be_at_the_physical_end() {
    let result = parse_streaming_with(&two_token_table(), "ab", |_, pos, _| {
        Some(NextToken {
            kind: if pos == 0 { 1 } else { 0 },
            start: pos as u32,
            end: 1,
        })
    });
    assert!(matches!(result, Err(GlrError::Lex(_))));
}

#[test]
fn batch_eof_cannot_hide_a_real_token() {
    let result = parse_tokens(&two_token_table(), &[(1, 0, 1), (0, 1, 1), (2, 1, 2)]);
    assert!(matches!(result, Err(GlrError::Lex(_))));
}

#[test]
fn batch_tokens_cannot_run_backwards() {
    let result = parse_tokens(&two_token_table(), &[(1, 7, 8), (2, 0, 1)]);
    assert!(matches!(result, Err(GlrError::Lex(_))));
}

#[test]
fn reserved_error_id_cannot_be_a_missing_terminal() {
    let mut table = single_token_table();
    table.symbol_to_index.remove(&SymbolId(1));
    table.symbol_to_index.insert(SymbolId(u16::MAX), 1);
    let result = parse_streaming_with(&table, "", single_byte_lexer);
    let Err(GlrError::UnexpectedToken(failure)) = result else {
        panic!("cannot manufacture a missing ERROR symbol");
    };
    assert!(failure.expected.is_empty());
}

#[test]
fn batch_unexpected_token_keeps_the_original_position_and_expectations() {
    let result = parse_tokens(&two_token_table(), &[(1, 0, 1), (99, 1, 2)]);
    let Err(GlrError::UnexpectedToken(error)) = result else {
        panic!("the unknown token cannot be silently replaced by b");
    };
    assert_eq!(error.byte_start..error.byte_end, 1..2);
    assert_eq!(error.found, Some(SymbolId(99)));
    assert!(!error.found_is_eof);
    assert_eq!(error.expected, [SymbolId(2)]);
}

#[test]
fn streaming_skip_keeps_real_token_and_whole_utf8_error_chunk() {
    let mut offsets = Vec::new();
    let forest = parse_streaming_with(&single_token_table(), "aλ", |input, pos, _| {
        offsets.push(pos);
        let ch = input.get(pos..)?.chars().next()?;
        Some(NextToken {
            kind: if ch == 'a' { 1 } else { 99 },
            start: pos as u32,
            end: (pos + ch.len_utf8()) as u32,
        })
    })
    .expect("retain the error after the complete prefix");
    assert_eq!(offsets, [0, 1]);
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start..view.span(root).end, 0..3);
    let [real, error] = view.best_children(root) else {
        panic!("expected the real token followed by one error chunk");
    };
    assert_eq!(view.kind(*real), 1);
    assert_eq!(view.span(*real).start..view.span(*real).end, 0..1);
    assert!(!view.error_meta(*real).is_error);
    assert!(view.error_meta(*error).is_error);
    assert_eq!(view.span(*error).start..view.span(*error).end, 1..3);
}

#[test]
fn oversized_terminal_ids_cannot_alias_a_real_token() {
    let table = single_token_table();
    let kind = u32::from(u16::MAX) + 2;
    assert!(
        parse_streaming_with(&table, "a", |_, _, _| {
            Some(NextToken {
                kind,
                start: 0,
                end: 1,
            })
        })
        .is_err()
    );
    assert!(parse_tokens(&table, &[(kind, 0, 1)]).is_err());
}

#[test]
fn streaming_missing_lookahead_reduces_the_real_prefix_before_inserting() {
    // S -> N b, N -> a. At EOF after 'a', the candidate 'b' first
    // triggers a reduction. The reduction must still see the real 'a'.
    let n = SymbolId(3);
    let s = SymbolId(4);
    let mut actions = vec![vec![vec![]; 5]; 5];
    actions[0][1].push(Action::Shift(StateId(1)));
    actions[1][2].push(Action::Reduce(RuleId(1)));
    actions[2][2].push(Action::Shift(StateId(3)));
    actions[3][0].push(Action::Reduce(RuleId(0)));
    actions[4][0].push(Action::Accept);
    let mut gotos = vec![vec![INV; 5]; 5];
    gotos[0][3] = StateId(2);
    gotos[0][4] = StateId(4);
    let rules = vec![
        ParseRule { lhs: s, rhs_len: 2 },
        ParseRule { lhs: n, rhs_len: 1 },
    ];
    let table = make_table(actions, gotos, rules, s, SymbolId(0), 3);
    let forest = parse_streaming_with(&table, "a  ", |_, pos, _| {
        Some(if pos == 0 {
            NextToken {
                kind: 1,
                start: 0,
                end: 1,
            }
        } else {
            NextToken {
                kind: 0,
                start: 3,
                end: 3,
            }
        })
    })
    .expect("repair the missing b");
    let view = forest.view();
    let root = view.roots()[0];
    let [prefix, missing] = view.best_children(root) else {
        panic!("S must contain N and the inserted b");
    };
    assert_eq!(forest.reduction_rule(root), Some(RuleId(0)));
    assert_eq!(forest.reduction_rule(*prefix), Some(RuleId(1)));
    assert_eq!(forest.reduction_rule(*missing), None);
    let real = view.best_children(*prefix)[0];
    assert_eq!(view.kind(real), 1);
    assert_eq!(view.span(real).start..view.span(real).end, 0..1);
    assert!(!view.error_meta(real).missing);
    assert_eq!(view.kind(*missing), 2);
    assert_eq!(view.span(*missing).start..view.span(*missing).end, 3..3);
    assert!(view.error_meta(*missing).missing);
    assert_eq!(view.span(root).start..view.span(root).end, 0..3);
}

#[test]
fn streaming_exhausted_eof_repair_reports_the_first_expected_terminal() {
    // S -> a b c b needs more insertions than the recovery budget. After
    // three speculative shifts only 'b' is viable, but the input needs 'a'.
    let s = SymbolId(4);
    let mut actions = vec![vec![vec![]; 5]; 6];
    for (from, token) in [1, 2, 3, 2].into_iter().enumerate() {
        actions[from][token].push(Action::Shift(StateId(from as u16 + 1)));
    }
    actions[4][0].push(Action::Reduce(RuleId(0)));
    actions[5][0].push(Action::Accept);
    let mut gotos = vec![vec![INV; 5]; 6];
    gotos[0][4] = StateId(5);
    let rules = vec![ParseRule { lhs: s, rhs_len: 4 }];
    let table = make_table(actions, gotos, rules, s, SymbolId(0), 4);
    let tokens = [(1, 0, 1), (2, 1, 2), (3, 2, 3), (2, 3, 4)];
    parse_tokens(&table, &tokens).expect("complete production accepts");

    let result = parse_streaming_with(&table, "", |_, _, _| None);
    let Err(GlrError::UnexpectedToken(failure)) = result else {
        panic!("expected a structured EOF failure");
    };
    assert!(failure.found_is_eof);
    assert_eq!(failure.byte_start..failure.byte_end, 0..0);
    assert_eq!(failure.expected, [SymbolId(1)]);
}

// ═══════════════════════════════════════════════════════════════════════
// 1. NextToken creation and properties
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn next_token_fields_are_accessible() {
    let tok = NextToken {
        kind: 5,
        start: 10,
        end: 20,
    };
    assert_eq!(tok.kind, 5);
    assert_eq!(tok.start, 10);
    assert_eq!(tok.end, 20);
}

#[test]
fn next_token_clone_produces_identical_copy() {
    let tok = NextToken {
        kind: 3,
        start: 0,
        end: 7,
    };
    let cloned = tok;
    assert_eq!(tok.kind, cloned.kind);
    assert_eq!(tok.start, cloned.start);
    assert_eq!(tok.end, cloned.end);
}

#[test]
fn next_token_debug_format_is_nonempty() {
    let tok = NextToken {
        kind: 1,
        start: 0,
        end: 1,
    };
    let dbg = format!("{:?}", tok);
    assert!(!dbg.is_empty());
    assert!(dbg.contains("NextToken"));
}

#[test]
fn next_token_zero_width_token() {
    let tok = NextToken {
        kind: 42,
        start: 5,
        end: 5,
    };
    assert_eq!(
        tok.start, tok.end,
        "zero-width tokens must have equal start/end"
    );
}

#[test]
fn next_token_max_u32_values() {
    let tok = NextToken {
        kind: u32::MAX,
        start: u32::MAX - 1,
        end: u32::MAX,
    };
    assert_eq!(tok.kind, u32::MAX);
    assert_eq!(tok.end - tok.start, 1);
}

// ═══════════════════════════════════════════════════════════════════════
// 2. LexMode creation and properties
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn lex_mode_default_values() {
    let mode = LexMode {
        lex_state: 0,
        external_lex_state: 0,
    };
    assert_eq!(mode.lex_state, 0);
    assert_eq!(mode.external_lex_state, 0);
}

#[test]
fn lex_mode_equality() {
    let a = LexMode {
        lex_state: 1,
        external_lex_state: 2,
    };
    let b = LexMode {
        lex_state: 1,
        external_lex_state: 2,
    };
    assert_eq!(a, b);
}

#[test]
fn lex_mode_inequality() {
    let a = LexMode {
        lex_state: 0,
        external_lex_state: 0,
    };
    let b = LexMode {
        lex_state: 1,
        external_lex_state: 0,
    };
    assert_ne!(a, b);
}

#[test]
fn lex_mode_from_parse_table_default_state() {
    let table = single_token_table();
    let mode = table.lex_mode(StateId(0));
    assert_eq!(mode.lex_state, 0);
    assert_eq!(mode.external_lex_state, 0);
}

#[test]
fn lex_mode_out_of_range_returns_default() {
    let table = single_token_table();
    let mode = table.lex_mode(StateId(9999));
    assert_eq!(mode.lex_state, 0);
    assert_eq!(mode.external_lex_state, 0);
}

// ═══════════════════════════════════════════════════════════════════════
// 3. Token stream parsing (parse_tokens)
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn parse_tokens_single_token_succeeds() {
    let table = single_token_table();
    let forest = parse_tokens(&table, &[(1, 0, 1)]).expect("single token should parse");
    let view = forest.view();
    assert!(!view.roots().is_empty());
}

#[test]
fn parse_tokens_two_tokens_succeeds() {
    let table = two_token_table();
    let forest = parse_tokens(&table, &[(1, 0, 1), (2, 1, 2)]).expect("two tokens should parse");
    let view = forest.view();
    assert!(!view.roots().is_empty());
}

#[test]
fn parse_tokens_three_tokens_succeeds() {
    let table = three_token_table();
    let forest =
        parse_tokens(&table, &[(1, 0, 1), (2, 1, 2), (3, 2, 3)]).expect("three tokens parse");
    let view = forest.view();
    assert!(!view.roots().is_empty());
}

#[test]
fn parse_tokens_empty_input_errors() {
    let table = single_token_table();
    let result = parse_tokens(&table, &[]);
    assert!(result.is_err());
}

#[test]
fn parse_tokens_wrong_token_no_shift() {
    let table = single_token_table();
    // Token kind 2 is nonterminal S — the driver may recover or error.
    // Either way, if it succeeds it should still produce a forest with roots.
    let result = parse_tokens(&table, &[(2, 0, 1)]);
    match result {
        Err(_) => {} // Expected: no valid shift for this token
        Ok(forest) => {
            // If recovery succeeded, the forest should still be valid
            let view = forest.view();
            assert!(!view.roots().is_empty());
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════
// 4. Streaming lexer (parse_streaming) – basic functionality
// ═══════════════════════════════════════════════════════════════════════

/// A lexer that always returns token kind=1 for a single byte "a".
fn single_byte_lexer(input: &str, pos: usize, _mode: LexMode) -> Option<NextToken> {
    let bytes = input.as_bytes();
    if pos >= bytes.len() {
        return None;
    }
    if bytes[pos] == b'a' {
        Some(NextToken {
            kind: 1,
            start: pos as u32,
            end: (pos + 1) as u32,
        })
    } else {
        None
    }
}

#[test]
fn parse_streaming_single_char_succeeds() {
    let table = single_token_table();
    let result = parse_streaming_with(&table, "a", single_byte_lexer);
    assert!(result.is_ok(), "streaming parse of 'a' should succeed");
}

#[test]
fn parse_streaming_span_tracking() {
    let table = single_token_table();
    let forest = parse_streaming_with(&table, "a", single_byte_lexer).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 1);
}

/// A lexer producing two distinct token types for "ab" input.
fn two_byte_lexer(input: &str, pos: usize, _mode: LexMode) -> Option<NextToken> {
    let bytes = input.as_bytes();
    if pos >= bytes.len() {
        return None;
    }
    match bytes[pos] {
        b'a' => Some(NextToken {
            kind: 1,
            start: pos as u32,
            end: (pos + 1) as u32,
        }),
        b'b' => Some(NextToken {
            kind: 2,
            start: pos as u32,
            end: (pos + 1) as u32,
        }),
        _ => None,
    }
}

#[test]
fn parse_streaming_two_token_sequence() {
    let table = two_token_table();
    let result = parse_streaming_with(&table, "ab", two_byte_lexer);
    assert!(result.is_ok(), "streaming parse of 'ab' should succeed");
}

// ═══════════════════════════════════════════════════════════════════════
// 5. Streaming lexer – empty input
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn parse_streaming_empty_string_result() {
    let table = single_token_table();
    let result = parse_streaming_with(&table, "", single_byte_lexer);
    // Empty input goes straight to EOF; the driver may recover or reject.
    match result {
        Err(e) => {
            let msg = e.to_string().to_lowercase();
            assert!(
                msg.contains("not accepted") || msg.contains("no valid") || msg.contains("eof"),
                "error should mention parse failure: {msg}"
            );
        }
        Ok(forest) => {
            // If recovery inserted a missing token, the forest is still valid
            let view = forest.view();
            assert!(!view.roots().is_empty());
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════
// 6. Streaming lexer – whitespace skipping
// ═══════════════════════════════════════════════════════════════════════

/// Lexer that skips whitespace before matching token kind=1 for 'a'.
fn whitespace_skipping_lexer(input: &str, pos: usize, _mode: LexMode) -> Option<NextToken> {
    let bytes = input.as_bytes();
    let mut p = pos;
    while p < bytes.len() && bytes[p].is_ascii_whitespace() {
        p += 1;
    }
    if p >= bytes.len() {
        return None;
    }
    if bytes[p] == b'a' {
        Some(NextToken {
            kind: 1,
            start: p as u32,
            end: (p + 1) as u32,
        })
    } else {
        None
    }
}

#[test]
fn parse_streaming_with_leading_whitespace() {
    let table = single_token_table();
    let result = parse_streaming_with(&table, "  a", whitespace_skipping_lexer);
    assert!(result.is_ok(), "lexer should skip leading whitespace");
}

#[test]
fn parse_streaming_whitespace_span_tracking() {
    let table = single_token_table();
    let forest = parse_streaming_with(&table, "  a", whitespace_skipping_lexer).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    // Token starts at byte 2 (after whitespace), ends at byte 3
    assert_eq!(view.span(root).start, 2);
    assert_eq!(view.span(root).end, 3);
}

// ═══════════════════════════════════════════════════════════════════════
// 7. Streaming lexer – multi-byte tokens
// ═══════════════════════════════════════════════════════════════════════

/// Lexer that recognizes "abc" as a single 3-byte token.
fn multi_byte_lexer(input: &str, pos: usize, _mode: LexMode) -> Option<NextToken> {
    let bytes = input.as_bytes();
    if pos + 3 <= bytes.len() && &bytes[pos..pos + 3] == b"abc" {
        Some(NextToken {
            kind: 1,
            start: pos as u32,
            end: (pos + 3) as u32,
        })
    } else {
        None
    }
}

#[test]
fn parse_streaming_multi_byte_token() {
    let table = single_token_table();
    let result = parse_streaming_with(&table, "abc", multi_byte_lexer);
    assert!(result.is_ok(), "3-byte token should parse");
}

#[test]
fn parse_streaming_multi_byte_span() {
    let table = single_token_table();
    let forest = parse_streaming_with(&table, "abc", multi_byte_lexer).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 3);
}

// ═══════════════════════════════════════════════════════════════════════
// 8. Streaming lexer – UTF-8 boundary handling
// ═══════════════════════════════════════════════════════════════════════

/// Lexer that handles multibyte UTF-8 by matching a known prefix.
fn utf8_lexer(input: &str, pos: usize, _mode: LexMode) -> Option<NextToken> {
    let remaining = &input[pos..];
    if remaining.starts_with('α') {
        // α is 2 bytes in UTF-8 (0xCE 0xB1)
        Some(NextToken {
            kind: 1,
            start: pos as u32,
            end: (pos + 'α'.len_utf8()) as u32,
        })
    } else {
        None
    }
}

#[test]
fn parse_streaming_utf8_two_byte_char() {
    let table = single_token_table();
    let result = parse_streaming_with(&table, "α", utf8_lexer);
    assert!(result.is_ok(), "2-byte UTF-8 char should parse");
}

#[test]
fn parse_streaming_utf8_span_is_byte_based() {
    let table = single_token_table();
    let forest = parse_streaming_with(&table, "α", utf8_lexer).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    // α is 2 bytes in UTF-8
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 2);
}

/// Lexer that matches a 4-byte UTF-8 character (emoji).
fn emoji_lexer(input: &str, pos: usize, _mode: LexMode) -> Option<NextToken> {
    let remaining = &input[pos..];
    if remaining.starts_with('🦀') {
        Some(NextToken {
            kind: 1,
            start: pos as u32,
            end: (pos + '🦀'.len_utf8()) as u32,
        })
    } else {
        None
    }
}

#[test]
fn parse_streaming_utf8_four_byte_char() {
    let table = single_token_table();
    let result = parse_streaming_with(&table, "🦀", emoji_lexer);
    assert!(result.is_ok(), "4-byte UTF-8 emoji should parse");
}

#[test]
fn parse_streaming_emoji_span_is_four_bytes() {
    let table = single_token_table();
    let forest = parse_streaming_with(&table, "🦀", emoji_lexer).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).end - view.span(root).start, 4);
}

// ═══════════════════════════════════════════════════════════════════════
// 9. Position tracking across multiple tokens
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn parse_tokens_position_tracking_contiguous() {
    let table = two_token_table();
    let forest = parse_tokens(&table, &[(1, 0, 5), (2, 5, 10)]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 10);
}

#[test]
fn parse_tokens_position_tracking_with_gaps() {
    // Tokens with gaps between them (whitespace)
    let table = two_token_table();
    let forest = parse_tokens(&table, &[(1, 0, 3), (2, 5, 8)]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 8);
}

#[test]
fn parse_tokens_children_have_correct_spans() {
    let table = two_token_table();
    let forest = parse_tokens(&table, &[(1, 0, 3), (2, 3, 7)]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    let children = view.best_children(root);
    assert_eq!(children.len(), 2);
    assert_eq!(view.span(children[0]).start, 0);
    assert_eq!(view.span(children[0]).end, 3);
    assert_eq!(view.span(children[1]).start, 3);
    assert_eq!(view.span(children[1]).end, 7);
}

// ═══════════════════════════════════════════════════════════════════════
// 10. Error handling in lexing
// ═══════════════════════════════════════════════════════════════════════

/// Lexer that always returns None (can't lex anything).
fn failing_lexer(_input: &str, _pos: usize, _mode: LexMode) -> Option<NextToken> {
    None
}

#[test]
fn parse_streaming_lexer_returns_none_errors() {
    let table = single_token_table();
    let result = parse_streaming_with(&table, "x", failing_lexer);
    assert!(result.is_err());
}

#[test]
fn parse_streaming_lex_error_message_mentions_position() {
    let table = single_token_table();
    let err = parse_streaming_with(&table, "x", failing_lexer)
        .err()
        .unwrap();
    let msg = err.to_string();
    // The error should mention the byte position where lexing failed
    assert!(
        msg.contains("byte 0") || msg.contains("lex") || msg.contains("no valid"),
        "error should mention position or lexing: {msg}"
    );
}

#[test]
fn glr_error_lex_variant_display() {
    let err = GlrError::Lex("test error".to_string());
    assert!(err.to_string().contains("test error"));
}

#[test]
fn glr_error_parse_variant_display() {
    let err = GlrError::Parse("parse failed".to_string());
    assert!(err.to_string().contains("parse failed"));
}

#[test]
fn glr_error_other_variant_display() {
    let err = GlrError::Other("other issue".to_string());
    assert!(err.to_string().contains("other issue"));
}

#[test]
fn glr_error_debug_is_nonempty() {
    let err = GlrError::Lex("x".into());
    let dbg = format!("{:?}", err);
    assert!(!dbg.is_empty());
}

// ═══════════════════════════════════════════════════════════════════════
// 11. Lex mode per state
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn lex_mode_varies_per_state() {
    let eof = SymbolId(0);
    let s = SymbolId(2);
    let rules = vec![ParseRule { lhs: s, rhs_len: 1 }];
    let actions = vec![
        vec![vec![], vec![Action::Shift(StateId(1))], vec![]],
        vec![vec![Action::Reduce(RuleId(0))], vec![], vec![]],
        vec![vec![Action::Accept], vec![], vec![]],
    ];
    let gotos = vec![
        vec![INV, INV, StateId(2)],
        vec![INV, INV, INV],
        vec![INV, INV, INV],
    ];
    let mut table = make_table(actions, gotos, rules, s, eof, 2);
    // Set distinct lex modes per state
    table.lex_modes = vec![
        LexMode {
            lex_state: 0,
            external_lex_state: 0,
        },
        LexMode {
            lex_state: 1,
            external_lex_state: 0,
        },
        LexMode {
            lex_state: 2,
            external_lex_state: 0,
        },
    ];

    assert_eq!(table.lex_mode(StateId(0)).lex_state, 0);
    assert_eq!(table.lex_mode(StateId(1)).lex_state, 1);
    assert_eq!(table.lex_mode(StateId(2)).lex_state, 2);
}

#[test]
fn streaming_lexer_receives_lex_mode() {
    let table = single_token_table();
    let lexer = |input: &str, pos: usize, mode: LexMode| -> Option<NextToken> {
        // Verify mode is valid (non-panicking access).
        let _ = mode.lex_state;
        let _ = mode.external_lex_state;
        let bytes = input.as_bytes();
        if pos >= bytes.len() {
            return None;
        }
        if bytes[pos] == b'a' {
            Some(NextToken {
                kind: 1,
                start: pos as u32,
                end: (pos + 1) as u32,
            })
        } else {
            None
        }
    };

    let result = parse_streaming_with(&table, "a", lexer);
    assert!(result.is_ok());
}

// ═══════════════════════════════════════════════════════════════════════
// 12. Valid symbols mask
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn valid_symbols_initial_state_has_shift() {
    let table = single_token_table();
    let mask = table.valid_symbols(StateId(0));
    // State 0 should have action for symbol 1 (shift a)
    assert!(mask.len() >= 2);
    assert!(!mask[0], "EOF should not be valid in initial state");
    assert!(mask[1], "terminal 'a' should be valid in initial state");
}

#[test]
fn valid_symbols_mask_matches_valid_symbols() {
    let table = single_token_table();
    let mask1 = table.valid_symbols(StateId(0));
    let mask2 = table.valid_symbols_mask(StateId(0));
    assert_eq!(mask1, mask2);
}

// ═══════════════════════════════════════════════════════════════════════
// 13. Parse table queries
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn is_terminal_check() {
    let table = single_token_table();
    assert!(table.is_terminal(SymbolId(0)), "EOF should be terminal");
    assert!(table.is_terminal(SymbolId(1)), "a should be terminal");
    assert!(!table.is_terminal(SymbolId(2)), "S should not be terminal");
}

#[test]
fn eof_symbol_accessor() {
    let table = single_token_table();
    assert_eq!(table.eof(), SymbolId(0));
}

#[test]
fn start_symbol_accessor() {
    let table = single_token_table();
    assert_eq!(table.start_symbol(), SymbolId(2));
}

#[test]
fn is_extra_with_empty_extras() {
    let table = single_token_table();
    assert!(!table.is_extra(SymbolId(0)));
    assert!(!table.is_extra(SymbolId(1)));
}

// ═══════════════════════════════════════════════════════════════════════
// 14. Large input / stress
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn parse_tokens_many_tokens() {
    // Build a grammar: S → a  but feed many tokens; only first matters
    // Actually, S→a only accepts one token, so this tests that the driver
    // correctly accepts with just the right token count.
    let table = single_token_table();
    let result = parse_tokens(&table, &[(1, 0, 1)]);
    assert!(result.is_ok());
}

#[test]
fn parse_streaming_large_single_token() {
    // A lexer that matches the entire input as one big token
    let table = single_token_table();
    let big_input = "a".repeat(10_000);

    let lexer = |input: &str, pos: usize, _mode: LexMode| -> Option<NextToken> {
        if pos == 0 {
            Some(NextToken {
                kind: 1,
                start: 0,
                end: input.len() as u32,
            })
        } else {
            None
        }
    };

    let result = parse_streaming_with(&table, &big_input, lexer);
    assert!(result.is_ok(), "large single token should parse");
    let forest = result.unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).end, 10_000);
}

// ═══════════════════════════════════════════════════════════════════════
// 15. Streaming lexer – lexer called with correct position
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn streaming_lexer_called_at_position_zero() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static CALLED_AT_ZERO: AtomicBool = AtomicBool::new(false);
    CALLED_AT_ZERO.store(false, Ordering::SeqCst);

    let table = single_token_table();
    let lexer = |_input: &str, pos: usize, _mode: LexMode| -> Option<NextToken> {
        if pos == 0 {
            CALLED_AT_ZERO.store(true, Ordering::SeqCst);
            Some(NextToken {
                kind: 1,
                start: 0,
                end: 1,
            })
        } else {
            None
        }
    };

    let _ = parse_streaming_with(&table, "a", lexer);
    assert!(
        CALLED_AT_ZERO.load(Ordering::SeqCst),
        "lexer must be called at position 0"
    );
}

// ═══════════════════════════════════════════════════════════════════════
// 16. Driver reuse
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn driver_can_be_reused_for_multiple_parses() {
    let table = single_token_table();
    let mut driver = Driver::new(&table);

    let r1 = driver.parse_tokens([(1u32, 0u32, 1u32)].iter().copied());
    assert!(r1.is_ok(), "first parse should succeed");

    let r2 = driver.parse_tokens([(1u32, 0u32, 5u32)].iter().copied());
    assert!(r2.is_ok(), "second parse should succeed");
}

// ═══════════════════════════════════════════════════════════════════════
// 17. Forest view after streaming parse
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn streaming_parse_forest_has_root() {
    let table = single_token_table();
    let forest = parse_streaming_with(&table, "a", single_byte_lexer).unwrap();
    let view = forest.view();
    assert_eq!(view.roots().len(), 1);
}

#[test]
fn streaming_parse_root_kind_is_start_symbol() {
    let table = single_token_table();
    let forest = parse_streaming_with(&table, "a", single_byte_lexer).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    // Start symbol is SymbolId(2) → kind should be 2
    assert_eq!(view.kind(root), 2);
}

#[test]
fn streaming_parse_root_has_terminal_child() {
    let table = single_token_table();
    let forest = parse_streaming_with(&table, "a", single_byte_lexer).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    let children = view.best_children(root);
    assert_eq!(children.len(), 1, "S→a should have 1 child");
    // Child should be terminal 'a' with kind=1
    assert_eq!(view.kind(children[0]), 1);
}

// ═══════════════════════════════════════════════════════════════════════
// 18. Streaming parse with two tokens spanning multiple bytes
// ═══════════════════════════════════════════════════════════════════════

/// Lexer that skips whitespace and produces two token types for "ab" input.
fn ws_two_byte_lexer(input: &str, pos: usize, _mode: LexMode) -> Option<NextToken> {
    let bytes = input.as_bytes();
    let mut p = pos;
    while p < bytes.len() && bytes[p].is_ascii_whitespace() {
        p += 1;
    }
    if p >= bytes.len() {
        return None;
    }
    match bytes[p] {
        b'a' => Some(NextToken {
            kind: 1,
            start: p as u32,
            end: (p + 1) as u32,
        }),
        b'b' => Some(NextToken {
            kind: 2,
            start: p as u32,
            end: (p + 1) as u32,
        }),
        _ => None,
    }
}

#[test]
fn streaming_two_tokens_with_whitespace() {
    let table = two_token_table();
    let result = parse_streaming_with(&table, "a b", ws_two_byte_lexer);
    assert!(
        result.is_ok(),
        "parse of 'a b' with whitespace should succeed"
    );
}

#[test]
fn streaming_two_tokens_span_correct_with_ws() {
    let table = two_token_table();
    let forest = parse_streaming_with(&table, "a b", ws_two_byte_lexer).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 3);
}
