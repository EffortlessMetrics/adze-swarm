//! Tests for the GLR parser driver (`adze_glr_core::driver`).
//!
//! Covers driver creation, token parsing, EOF handling, error paths,
//! shift-reduce / reduce-reduce conflicts, ambiguity, and driver reuse.
//!
//! Note: These tests use manually constructed parse tables that don't satisfy
//! all strict invariants (e.g., EOF/END parity). They are only compiled when
//! the `strict-invariants` feature is disabled.

#![cfg(not(feature = "strict-invariants"))]

use adze_glr_core::conflict_inspection::{ConflictType, cell_has_conflict, classify_conflict};
use adze_glr_core::driver::GlrError;
use adze_glr_core::{
    Action, Driver, Forest, GLRError, LexMode, ParseRule, ParseTable, SymbolMetadata,
};
use adze_ir::{Grammar, RuleId, StateId, SymbolId};
use std::collections::BTreeMap;

#[path = "support/trees.rs"]
mod trees;
use trees::trees;

// ─── Helpers ─────────────────────────────────────────────────────────

/// Build a hand-crafted ParseTable from raw action/goto matrices.
///
/// `states`: `[state][symbol_col] -> ActionCell`
/// `gotos`:  `[state][nonterminal_col] -> StateId`  (use `INV` for no-goto)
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
    let inv = StateId(65535);
    for i in 0..gotos.first().map(|g| g.len()).unwrap_or(0) {
        for row in &gotos {
            if row[i] != inv {
                nonterminal_to_index.insert(SymbolId(i as u16), i);
                break;
            }
        }
    }

    let sym_meta = vec![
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
        symbol_count
    ];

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
        symbol_metadata: sym_meta,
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
        dynamic_prec_by_rule: vec![0; 64],
        rule_assoc_by_rule: vec![0; 64],
        alias_sequences: vec![],
        field_names: vec![],
        goto_indexing: adze_glr_core::GotoIndexing::NonterminalMap,
        field_map: BTreeMap::new(),
        external_scanner_states: vec![],
    }
}

const INV: StateId = StateId(65535);

/// Grammar:  S → a          (single terminal)
/// Symbols:  0=EOF  1=a  2=S
/// States:   0: shift a→1         goto S→2
///           1: reduce(0) on EOF
///           2: accept on EOF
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

/// Grammar:  S → a b        (two terminals)
/// Symbols:  0=EOF  1=a  2=b  3=S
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

/// Parse helper — feeds token tuples through a Driver.
fn parse_with(table: &ParseTable, tokens: &[(u32, u32, u32)]) -> Result<Forest, GlrError> {
    let mut driver = Driver::new(table);
    driver.parse_tokens(tokens.iter().copied())
}

// ═══════════════════════════════════════════════════════════════════════
// 1. Driver creation
// ═══════════════════════════════════════════════════════════════════════

fn acceptance_routes(
    table: &ParseTable,
    input: &str,
) -> [(&'static str, Result<Forest, GlrError>); 3] {
    use adze_glr_core::ts_lexer::NextToken;
    let end = input.len() as u32;
    let tokens = (0..end).map(|i| (1, i, i + 1)).collect::<Vec<_>>();
    let streaming = Driver::new(table).parse_streaming(
        input,
        |source, pos, _| {
            let at_end = pos == source.len();
            Some(NextToken {
                kind: u32::from(!at_end),
                start: pos as u32,
                end: (pos + usize::from(!at_end)) as u32,
            })
        },
        None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
    );
    let implicit = parse_with(table, &tokens);
    let mut explicit = tokens;
    explicit.push((0, end, end));
    [
        ("explicit EOF", parse_with(table, &explicit)),
        ("implicit EOF", implicit),
        ("streaming", streaming),
    ]
}

fn check_invalid_accept(table: &ParseTable, input: &str, expected: &str) {
    for (route, result) in acceptance_routes(table, input) {
        match result {
            Err(GlrError::Parse(reason)) if reason.contains(expected) => {}
            Err(other) => panic!("{route}: wrong refusal: {other}"),
            Ok(_) => panic!("{route}: accepted an incomplete parse"),
        }
    }
}

#[test]
fn declared_extra_self_loop_does_not_hide_a_required_shift() {
    use adze_glr_core::ts_lexer::NextToken;

    // S → a b. The same b has an extra self-loop at the start and an
    // ordinary, required transition after a.
    let mut table = two_token_table();
    table.extras.push(SymbolId(2));
    table.action_table[0][2] = vec![Action::Shift(StateId(0))];
    let source = "bab";
    let streaming = Driver::new(&table).parse_streaming(
        source,
        |input, pos, _| {
            Some(NextToken {
                kind: if input.as_bytes()[pos] == b'a' { 1 } else { 2 },
                start: pos as u32,
                end: pos as u32 + 1,
            })
        },
        None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
    );
    let fixed = parse_with(&table, &[(2, 0, 1), (1, 1, 2), (2, 2, 3), (0, 3, 3)]);
    for result in [streaming, fixed] {
        let forest = result.unwrap();
        let view = forest.view();
        let [root] = view.roots() else {
            panic!("one root")
        };
        assert_eq!(view.span(*root).start, 1);
        assert_eq!(view.span(*root).end, 3);
    }
}

#[test]
fn a_nonterminal_goto_at_the_same_column_is_not_a_required_extra() {
    // S → a b, with an extra a between the tokens. A compact GOTO table
    // may assign S the column used by a in the independent ACTION table.
    let mut table = two_token_table();
    table.extras.push(SymbolId(1));
    table.action_table[1][1] = vec![Action::Shift(StateId(1))];
    table.nonterminal_to_index.insert(SymbolId(3), 1);
    table.goto_indexing = adze_glr_core::GotoIndexing::NonterminalMap;
    table.goto_table[0][1] = StateId(3);
    table.goto_table[1][1] = StateId(1);
    table.index_to_symbol.push(SymbolId(3));
    let forest = parse_with(&table, &[(1, 0, 1), (1, 1, 2), (2, 2, 3)]).unwrap();
    let view = forest.view();
    let [root] = view.roots() else {
        panic!("one root")
    };
    let spans = view
        .best_children(*root)
        .iter()
        .map(|&id| {
            let span = view.span(id);
            span.start..span.end
        })
        .collect::<Vec<_>>();
    assert_eq!(spans, [0..1, 2..3]);
}

#[test]
fn nullable_children_follow_the_pending_token_across_skipped_bytes() {
    use adze_glr_core::ts_lexer::NextToken;
    // S → P a P b P, P → ε. The lexer skips gaps before both tokens and EOF.
    let mut actions = vec![vec![vec![]; 5]; 7];
    let mut gotos = vec![vec![INV; 5]; 7];
    for (state, lookahead) in [(0, 1), (2, 2), (4, 0)] {
        actions[state][lookahead].push(Action::Reduce(RuleId(0)));
        gotos[state][3] = StateId(state as u16 + 1);
    }
    actions[1][1].push(Action::Shift(StateId(2)));
    actions[3][2].push(Action::Shift(StateId(4)));
    actions[5][0].push(Action::Reduce(RuleId(1)));
    actions[6][0].push(Action::Accept);
    gotos[0][4] = StateId(6);
    let rules = vec![
        ParseRule {
            lhs: SymbolId(3),
            rhs_len: 0,
        },
        ParseRule {
            lhs: SymbolId(4),
            rhs_len: 5,
        },
    ];
    let table = make_table(actions, gotos, rules, SymbolId(4), SymbolId(0), 3);
    let fixed = parse_with(&table, &[(1, 1, 2), (2, 3, 4), (0, 5, 5)]);
    let streaming = Driver::new(&table).parse_streaming(
        " a b ",
        |_, pos, _| {
            let (kind, start, end) = match pos {
                0 => (1, 1, 2),
                2 => (2, 3, 4),
                4 => (0, 5, 5),
                _ => panic!("unexpected cursor {pos}"),
            };
            Some(NextToken { kind, start, end })
        },
        None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
    );
    for result in [fixed, streaming] {
        let forest = result.unwrap();
        let view = forest.view();
        let [root] = view.roots() else {
            panic!("one root")
        };
        let spans: Vec<_> = view
            .best_children(*root)
            .iter()
            .map(|&id| {
                let span = view.span(id);
                span.start..span.end
            })
            .collect();
        assert_eq!(spans, [1..1, 1..2, 3..3, 3..4, 5..5]);
    }
}

#[test]
fn reducing_the_start_is_not_an_implicit_accept() {
    use adze_glr_core::ts_lexer::NextToken;
    let mut table = single_token_table();
    for accepted in [true, false] {
        table.action_table[2][0] = if accepted {
            vec![Action::Fork(vec![Action::Fork(vec![Action::Accept])])]
        } else {
            Vec::new()
        };
        let streaming = Driver::new(&table).parse_streaming(
            "a",
            |_, pos, _| {
                Some(NextToken {
                    kind: u32::from(pos == 0),
                    start: pos as u32,
                    end: 1,
                })
            },
            None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
        );
        for (route, result) in [
            ("explicit EOF", parse_with(&table, &[(1, 0, 1), (0, 1, 1)])),
            ("streaming", streaming),
            ("implicit EOF", parse_with(&table, &[(1, 0, 1)])),
        ] {
            match result {
                Ok(forest) if accepted => {
                    let view = forest.view();
                    let [root] = view.roots() else {
                        panic!("{route}: expected a single derivation");
                    };
                    assert_eq!(view.kind(*root), 2);
                    assert_eq!(forest.reduction_rule(*root), Some(RuleId(0)));
                }
                Err(GlrError::UnexpectedToken(err)) if !accepted => {
                    assert!(err.found_is_eof, "{route}");
                    assert_eq!((err.byte_start, err.byte_end), (1, 1), "{route}");
                }
                Ok(_) => panic!("{route}: accepted a start symbol without Accept"),
                Err(err) => panic!("{route}: wrong outcome: {err}"),
            }
        }
    }
}

#[test]
fn a_complete_root_survives_an_accept_that_would_discard_a_prefix() {
    let mut table = single_token_table();
    table.action_table[1][1] = vec![Action::Shift(StateId(1))];
    table.goto_table[1][2] = StateId(2);
    table.rules.push(ParseRule {
        lhs: SymbolId(2),
        rhs_len: 2,
    });
    for order in [[0, 1], [1, 0]] {
        // One branch reduces only the second terminal. That stack reaches
        // Accept with [a, S]. Its sibling reduces the full [a, a] to S.
        table.action_table[1][0] = vec![Action::Fork(
            order
                .into_iter()
                .map(|rule| Action::Reduce(RuleId(rule)))
                .collect(),
        )];
        for (route, result) in acceptance_routes(&table, "aa") {
            let forest = result.unwrap_or_else(|err| panic!("{route} {order:?}: {err}"));
            let view = forest.view();
            let [root] = view.roots() else {
                panic!("{route}: need one complete root")
            };
            assert_eq!(view.kind(*root), 2);
            assert_eq!(forest.reduction_rule(*root), Some(RuleId(1)));
            let span = view.span(*root);
            assert_eq!(span.start..span.end, 0..2);
            let children: Vec<_> = view
                .best_children(*root)
                .iter()
                .map(|&child| {
                    let span = view.span(child);
                    (view.kind(child), span.start..span.end)
                })
                .collect();
            assert_eq!(children, [(1, 0..1), (1, 1..2)]);
        }
    }
}

#[test]
fn only_the_start_reduction_survives_a_terminal_accept() {
    let mut table = single_token_table();
    table.action_table[1][0] = vec![Action::Accept, Action::Reduce(RuleId(0))];
    for (route, result) in acceptance_routes(&table, "a") {
        let forest = result.unwrap_or_else(|err| panic!("{route}: {err}"));
        let view = forest.view();
        let [root] = view.roots() else {
            panic!("{route}: need one start root")
        };
        assert_eq!(view.kind(*root), 2);
        assert_eq!(forest.reduction_rule(*root), Some(RuleId(0)));
    }
}

#[test]
fn invalid_accept_cannot_discard_a_prefix() {
    let mut table = single_token_table();
    // Shift two terminals. Only the second reduces to the start symbol.
    table.action_table[1][1] = vec![Action::Shift(StateId(1))];
    table.goto_table[1][2] = StateId(2);
    check_invalid_accept(&table, "aa", "stack");
}

#[test]
fn invalid_accept_requires_the_declared_start() {
    let mut table = single_token_table();
    table.start_symbol = SymbolId(3);
    check_invalid_accept(&table, "a", "start");
}

#[test]
fn invalid_accept_on_a_real_lookahead_cannot_discard_a_suffix() {
    let mut table = single_token_table();
    table.action_table[1][1] = vec![Action::Reduce(RuleId(0))];
    table.action_table[2][1] = vec![Action::Accept];
    check_invalid_accept(&table, "aa", "EOF");
}

#[test]
fn driver_creation_from_single_token_table() {
    let table = single_token_table();
    let _driver = Driver::new(&table);
}

#[test]
fn driver_creation_from_two_token_table() {
    let table = two_token_table();
    let _driver = Driver::new(&table);
}

#[test]
fn driver_creation_from_default_table() {
    // Default table has eof_symbol = SymbolId(0) but empty action table,
    // so we must at least put EOF in symbol_to_index for the debug_assert.
    let mut table = ParseTable::default();
    table.symbol_to_index.insert(SymbolId(0), 0);
    let _driver = Driver::new(&table);
}

// ═══════════════════════════════════════════════════════════════════════
// 2. Parsing empty input
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn empty_input_errors_when_grammar_requires_token() {
    let table = single_token_table();
    let result = parse_with(&table, &[]);
    assert!(result.is_err(), "grammar S→a must reject empty input");
}

#[test]
fn empty_input_error_message_mentions_eof() {
    let table = single_token_table();
    let err = parse_with(&table, &[]).err().expect("should be Err");
    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("eof") || msg.contains("not accepted") || msg.contains("no valid"),
        "error should mention EOF / not accepted: {msg}"
    );
}

// ═══════════════════════════════════════════════════════════════════════
// 3. Parsing single token
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn single_token_parse_succeeds() {
    let table = single_token_table();
    let forest = parse_with(&table, &[(1, 0, 1)]).expect("S→a should accept 'a'");
    let view = forest.view();
    assert!(
        !view.roots().is_empty(),
        "forest must have at least one root"
    );
}

#[test]
fn single_token_root_span_correct() {
    let table = single_token_table();
    let forest = parse_with(&table, &[(1, 0, 5)]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 5);
}

#[test]
fn single_token_root_has_children() {
    let table = single_token_table();
    let forest = parse_with(&table, &[(1, 0, 1)]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    let children = view.best_children(root);
    // S → a  means root should have the terminal as a child
    assert!(
        !children.is_empty(),
        "root node S should have child terminal 'a'"
    );
}

// ═══════════════════════════════════════════════════════════════════════
// 4. Parsing multiple tokens
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn two_token_parse_succeeds() {
    let table = two_token_table();
    let forest = parse_with(&table, &[(1, 0, 1), (2, 1, 2)]).expect("S→a b should accept 'ab'");
    let view = forest.view();
    assert!(!view.roots().is_empty());
}

#[test]
fn two_token_span_covers_full_input() {
    let table = two_token_table();
    let forest = parse_with(&table, &[(1, 0, 3), (2, 3, 7)]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 7);
}

#[test]
fn two_token_root_has_two_children() {
    let table = two_token_table();
    let forest = parse_with(&table, &[(1, 0, 1), (2, 1, 2)]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(
        view.best_children(root).len(),
        2,
        "S → a b should have 2 children"
    );
}

// ═══════════════════════════════════════════════════════════════════════
// 5. Shift-reduce conflict (GLR fork)
// ═══════════════════════════════════════════════════════════════════════

/// Grammar with a shift-reduce conflict:
///   S → E          rule 0
///   E → E a        rule 1   (left-recursive)
///   E → a          rule 2
///
/// Symbols: 0=EOF 1=a 2=S 3=E
///
/// State 2 on 'a': Shift(4) AND Reduce(2).
/// This is a classic shift-reduce conflict that GLR handles by forking.
fn shift_reduce_table() -> ParseTable {
    let eof = SymbolId(0);
    let s = SymbolId(2);
    let e = SymbolId(3);

    let rules = vec![
        ParseRule { lhs: s, rhs_len: 1 }, // S → E
        ParseRule { lhs: e, rhs_len: 2 }, // E → E a
        ParseRule { lhs: e, rhs_len: 1 }, // E → a
    ];

    // 5 states:
    //  0: shift a→1, goto E→2, goto S→3
    //  1: reduce(2) on EOF, reduce(2) on a
    //  2: shift a→4 AND reduce on EOF  (conflict on 'a': shift+reduce)
    //  3: accept on EOF
    //  4: reduce(1) on EOF, reduce(1) on a
    let actions = vec![
        // state 0
        vec![vec![], vec![Action::Shift(StateId(1))], vec![], vec![]],
        // state 1: after seeing first 'a', reduce E→a
        vec![
            vec![Action::Reduce(RuleId(2))],
            vec![Action::Reduce(RuleId(2))],
            vec![],
            vec![],
        ],
        // state 2: after goto E  — shift-reduce conflict on 'a'
        vec![
            vec![Action::Reduce(RuleId(0))], // EOF: reduce S→E
            vec![Action::Shift(StateId(4))], // 'a': shift (extend E→E a)
            vec![],
            vec![],
        ],
        // state 3: accept
        vec![vec![Action::Accept], vec![], vec![], vec![]],
        // state 4: after E a, reduce E→E a
        vec![
            vec![Action::Reduce(RuleId(1))],
            vec![Action::Reduce(RuleId(1))],
            vec![],
            vec![],
        ],
    ];

    let gotos = vec![
        vec![INV, INV, StateId(3), StateId(2)], // state 0: S→3, E→2
        vec![INV, INV, INV, INV],
        vec![INV, INV, INV, INV],
        vec![INV, INV, INV, INV],
        vec![INV, INV, INV, INV],
    ];

    make_table(actions, gotos, rules, s, eof, 2)
}

#[test]
fn shift_reduce_single_a_parses() {
    let table = shift_reduce_table();
    let forest = parse_with(&table, &[(1, 0, 1)]).expect("single 'a' should parse");
    assert!(!forest.view().roots().is_empty());
}

#[test]
fn shift_reduce_two_a_parses() {
    let table = shift_reduce_table();
    let forest = parse_with(&table, &[(1, 0, 1), (1, 1, 2)]).expect("'a a' should parse via E→E a");
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 2);
}

#[test]
fn shift_reduce_three_a_parses() {
    let table = shift_reduce_table();
    let forest = parse_with(&table, &[(1, 0, 1), (1, 1, 2), (1, 2, 3)])
        .expect("'a a a' should parse via repeated E→E a");
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).end, 3);
}

// ═══════════════════════════════════════════════════════════════════════
// 6. Reduce-reduce conflict
// ═══════════════════════════════════════════════════════════════════════

/// Grammar with a reduce-reduce conflict:
///   S → A | B       (rule 0: S→A, rule 1: S→B)
///   A → a           (rule 2)
///   B → a           (rule 3)
///
/// Symbols: 0=EOF  1=a  2=S  3=A  4=B
///
/// After shifting 'a' (state 1), both Reduce(2) and Reduce(3) are valid on EOF.
fn reduce_reduce_table() -> ParseTable {
    let eof = SymbolId(0);
    let s = SymbolId(2);
    let a_nt = SymbolId(3);
    let b_nt = SymbolId(4);

    let rules = vec![
        ParseRule { lhs: s, rhs_len: 1 }, // S → A
        ParseRule { lhs: s, rhs_len: 1 }, // S → B
        ParseRule {
            lhs: a_nt,
            rhs_len: 1,
        }, // A → a
        ParseRule {
            lhs: b_nt,
            rhs_len: 1,
        }, // B → a
    ];

    // States:
    //  0: shift a→1, goto A→2, goto B→3, goto S→4
    //  1: reduce(2) AND reduce(3) on EOF  ← reduce-reduce conflict
    //  2: reduce(0) on EOF  (S→A)
    //  3: reduce(1) on EOF  (S→B)
    //  4: accept on EOF
    let actions = vec![
        // state 0
        vec![
            vec![],
            vec![Action::Shift(StateId(1))],
            vec![],
            vec![],
            vec![],
        ],
        // state 1: reduce-reduce conflict
        vec![
            vec![Action::Reduce(RuleId(2)), Action::Reduce(RuleId(3))],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
        // state 2: S→A
        vec![
            vec![Action::Reduce(RuleId(0))],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
        // state 3: S→B
        vec![
            vec![Action::Reduce(RuleId(1))],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
        // state 4: accept
        vec![vec![Action::Accept], vec![], vec![], vec![], vec![]],
    ];

    let gotos = vec![
        vec![INV, INV, StateId(4), StateId(2), StateId(3)],
        vec![INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV],
    ];

    make_table(actions, gotos, rules, s, eof, 2)
}

#[test]
fn reduce_reduce_parses_despite_conflict() {
    let table = reduce_reduce_table();
    let conflict_cell = &table.action_table[1][0];

    assert!(cell_has_conflict(conflict_cell));
    assert_eq!(classify_conflict(conflict_cell), ConflictType::ReduceReduce);

    let forest = parse_with(&table, &[(1, 0, 1)])
        .expect("reduce-reduce conflict should still produce a parse");
    assert!(!forest.view().roots().is_empty());
}

#[test]
fn reduce_reduce_forest_retains_every_derivation() {
    let table = reduce_reduce_table();
    let forest = parse_with(&table, &[(1, 0, 1)])
        .expect("reduce-reduce conflict should still produce a parse");
    assert_eq!(forest.view().roots().len(), 1, "equal stacks share a root");
    assert_eq!(
        trees(&forest).len(),
        2,
        "reduce/reduce should retain both derivations for ambiguity materialization"
    );
}

#[test]
fn all_eof_paths_retain_both_nested_reduce_reduce_derivations() {
    use adze_glr_core::ts_lexer::NextToken;
    type NoScanner = fn(&str, usize, &[bool], LexMode) -> Option<NextToken>;

    let mut table = reduce_reduce_table();
    table.action_table[1][0] = vec![Action::Fork(vec![
        Action::Reduce(RuleId(2)),
        Action::Fork(vec![Action::Reduce(RuleId(3))]),
    ])];
    let implicit = parse_with(&table, &[(1, 0, 1)]).expect("implicit EOF");
    let explicit = parse_with(&table, &[(1, 0, 1), (0, 1, 1)]).expect("explicit EOF");
    let streaming = Driver::new(&table)
        .parse_streaming(
            "a",
            |_, _, _| {
                Some(NextToken {
                    kind: 1,
                    start: 0,
                    end: 1,
                })
            },
            None::<NoScanner>,
        )
        .expect("streaming EOF");
    for forest in [implicit, explicit, streaming] {
        let view = forest.view();
        assert_eq!(forest.reduction_rule(u32::MAX), None);
        let mut derivations = trees(&forest)
            .iter()
            .map(|tree| {
                let root = tree.root;
                let [child] = tree.children(root) else {
                    panic!("expected S -> A or S -> B")
                };
                let (outer, inner) = match view.kind(*child) {
                    3 => (0, 2),
                    4 => (1, 3),
                    other => panic!("unexpected reduction child {other}"),
                };
                assert_eq!(tree.rule(root), Some(RuleId(outer)));
                assert_eq!(tree.rule(*child), Some(RuleId(inner)));
                let [leaf] = view.best_children(*child) else {
                    panic!("expected terminal child")
                };
                assert_eq!(forest.reduction_rule(*leaf), None);
                view.kind(*child)
            })
            .collect::<Vec<_>>();
        derivations.sort_unstable();
        assert_eq!(derivations, [3, 4]);
    }
}

#[test]
fn shared_error_chunks_keep_both_prefixes_until_the_suffix_selects_one()
-> Result<(), Box<dyn std::error::Error>> {
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton, ts_lexer::NextToken};
    use adze_ir::builder::GrammarBuilder;
    type NoScanner = fn(&str, usize, &[bool], LexMode) -> Option<NextToken>;

    // Both stacks reach the same LR state after 'b'. A skipped 'x' gives
    // them the same final forest node, but their prefixes still differ.
    for distinct in [true, false] {
        let mut left = vec!["left", "tail", "c"];
        let mut right = vec!["right", "tail", "c"];
        if distinct {
            left.push("d");
            right.push("e");
        }
        let grammar = GrammarBuilder::new("shared_error")
            .token("a", "a")
            .token("b", "b")
            .token("c", "c")
            .token("d", "d")
            .token("e", "e")
            .token("x", "x")
            .rule("start", left)
            .rule("start", right)
            .rule("left", vec!["a"])
            .rule("right", vec!["a"])
            .rule("tail", vec!["b"])
            .start("start")
            .try_build()?;
        let table = build_lr1_automaton(&grammar, &FirstFollowSets::compute(&grammar)?)?;
        let left = u32::from(grammar.find_symbol_by_name("left").ok_or("left")?.0);
        let right = u32::from(grammar.find_symbol_by_name("right").ok_or("right")?.0);
        let cases = if distinct {
            [("abxcd", vec![left]), ("abxce", vec![right])]
        } else {
            [("abxc", vec![left, right]), ("abxxc", vec![left, right])]
        };
        for (input, expected) in cases {
            let forest = Driver::new(&table).parse_streaming(
                input,
                |s, p, _| {
                    Some(NextToken {
                        kind: u32::from(grammar.find_symbol_by_name(s.get(p..p + 1)?)?.0),
                        start: p as u32,
                        end: (p + 1) as u32,
                    })
                },
                None::<NoScanner>,
            )?;
            #[cfg(any(feature = "test-api", feature = "test_helpers"))]
            assert_eq!(
                forest.debug_error_stats(),
                (true, 0, input.matches('x').count() as u32),
                "{input}"
            );
            let view = forest.view();
            let mut prefixes = Vec::new();
            for tree in trees(&forest) {
                let children = tree.children(tree.root);
                let expected_rule = if view.kind(children[0]) == left { 0 } else { 1 };
                assert_eq!(tree.rule(tree.root), Some(RuleId(expected_rule)), "{input}");
                let mut pending = children.to_vec();
                while let Some(id) = pending.pop() {
                    let branch = tree.children(id);
                    if branch.is_empty() {
                        assert_eq!(forest.reduction_rule(id), None, "{input} terminal {id}");
                    } else {
                        let reduced = tree.rule(id).ok_or("lost syntax rule")?;
                        let rule = &table.rules[usize::from(reduced.0)];
                        assert_eq!(view.kind(id), u32::from(rule.lhs.0));
                        pending.extend_from_slice(branch);
                    }
                }
                prefixes.push(view.kind(children[0]));
                let last = *children.last().ok_or("suffix")?;
                assert!(!view.error_meta(last).missing);
                assert_eq!(view.span(last).end as usize, input.len());
            }
            prefixes.sort_unstable();
            assert_eq!(prefixes, expected, "{input}");
        }
    }
    Ok(())
}

#[test]
fn reduce_reduce_root_span() {
    let table = reduce_reduce_table();
    let forest = parse_with(&table, &[(1, 0, 1)]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 1);
}

// ═══════════════════════════════════════════════════════════════════════
// 7. EOF handling
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn eof_triggers_accept_on_valid_input() {
    let table = single_token_table();
    // After the token stream ends the driver enters the EOF phase
    // which should find Accept in the table and succeed.
    let result = parse_with(&table, &[(1, 0, 1)]);
    assert!(result.is_ok(), "valid input should accept at EOF");
}

#[test]
fn eof_symbol_present_in_table() {
    let table = single_token_table();
    assert!(
        table.symbol_to_index.contains_key(&table.eof_symbol),
        "EOF symbol must be indexed"
    );
}

#[test]
fn eof_distinct_from_start_symbol() {
    let table = single_token_table();
    assert_ne!(
        table.eof_symbol, table.start_symbol,
        "EOF and start symbol must be distinct"
    );
}

// ═══════════════════════════════════════════════════════════════════════
// 8. Error on invalid token
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn invalid_token_kind_errors_or_recovers() {
    let table = single_token_table();
    // Symbol 99 does not exist in the grammar.
    // The driver may either reject outright or attempt error recovery.
    // Either outcome is acceptable for a GLR parser with recovery.
    let _result = parse_with(&table, &[(99, 0, 1)]);
}

#[test]
fn wrong_token_sequence_errors_or_recovers() {
    let table = two_token_table();
    // Grammar expects a(1) b(2), feed b(2) a(1).
    // GLR driver may recover via insertion; we just verify no panic.
    let _result = parse_with(&table, &[(2, 0, 1), (1, 1, 2)]);
}

#[test]
fn extra_tokens_errors_or_recovers() {
    let table = single_token_table();
    // Feed two tokens when grammar only accepts one.
    // GLR driver may recover; we just verify no panic.
    let _result = parse_with(&table, &[(1, 0, 1), (1, 1, 2)]);
}

// ═══════════════════════════════════════════════════════════════════════
// 9. Ambiguity / multiple parse trees
// ═══════════════════════════════════════════════════════════════════════

/// Build an ambiguous grammar via the pipeline:
///   S → S S | a
/// Input "a a" can be parsed as (S (S a) (S a)) or differently
/// when more tokens are present. Even with two tokens the grammar
/// is unambiguous, but the table construction handles the conflict.
fn ambiguous_grammar_table() -> Result<ParseTable, GLRError> {
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_ir::builder::GrammarBuilder;

    let mut grammar = GrammarBuilder::new("ambig")
        .token("a", "a")
        .rule("S", vec!["S", "S"])
        .rule("S", vec!["a"])
        .start("S")
        .build();

    let ff = FirstFollowSets::compute_normalized(&mut grammar)?;
    build_lr1_automaton(&grammar, &ff)
}

#[test]
fn ambiguous_grammar_table_builds() {
    ambiguous_grammar_table().expect("ambiguous grammar should build a parse table");
}

#[test]
fn ambiguous_grammar_two_tokens_parse() {
    let table = ambiguous_grammar_table().unwrap();
    adze_glr_core::sanity_check_tables(&table).expect("sanity");

    let a_id = {
        let mut id = None;
        for (&sym, tok) in &table.grammar.tokens {
            if tok.name == "a" {
                id = Some(sym);
            }
        }
        id.expect("token 'a' should exist")
    };

    let mut driver = Driver::new(&table);
    let forest = driver
        .parse_tokens(
            [(a_id.0 as u32, 0u32, 1u32), (a_id.0 as u32, 1, 2)]
                .iter()
                .copied(),
        )
        .expect("S→S S | a should parse 'a a'");

    let view = forest.view();
    assert!(!view.roots().is_empty(), "should produce at least one root");
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 2);
}

#[test]
fn ambiguous_grammar_small_input_remains_under_active_stack_limit() {
    let table = ambiguous_grammar_table().unwrap();

    let a_id = {
        let mut id = None;
        for (&sym, tok) in &table.grammar.tokens {
            if tok.name == "a" {
                id = Some(sym);
            }
        }
        id.expect("token 'a' should exist")
    };

    let tokens = (0..4).map(|i| (a_id.0 as u32, i, i + 1));
    let mut driver = Driver::new(&table);
    let forest = driver
        .parse_tokens(tokens)
        .expect("ambiguous grammar should parse short input within stack cap");

    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, 4);
}

#[test]
fn ambiguous_grammar_counts_every_tree_of_long_input() {
    // `S → S S | a` has one tree per binary bracketing, a Catalan number.
    // The driver once refused the 9-token input because each had a stack.
    let table = ambiguous_grammar_table().unwrap();
    let a = table
        .grammar
        .tokens
        .iter()
        .find_map(|(&id, token)| (token.name == "a").then_some(u32::from(id.0)))
        .expect("token 'a' should exist");
    let mut catalan = vec![1u128];
    for length in 1..=60u32 {
        let next = (0..catalan.len())
            .map(|left| catalan[left] * catalan[catalan.len() - 1 - left])
            .sum();
        catalan.push(next);
        if !matches!(length, 1 | 2 | 8 | 9 | 60) {
            continue;
        }
        let mut driver = Driver::new(&table);
        let forest = driver
            .parse_tokens((0..length).map(|i| (a, i, i + 1)))
            .unwrap_or_else(|error| panic!("{length} tokens: {error}"));
        assert_eq!(driver.active_stack_limit_failure(), None);
        let view = forest.view();
        let [root] = view.roots() else {
            panic!("{length} tokens: expected one shared root");
        };
        // Children precede parents, so one pass in ID order can count.
        let mut counts = BTreeMap::<u32, u128>::new();
        for id in 0..=*root {
            let count = |children: &[u32]| children.iter().map(|id| counts[id]).product::<u128>();
            let later = forest.later_derivations(id).into_iter();
            let total = count(view.best_children(id))
                + later.map(|(children, _)| count(children)).sum::<u128>();
            counts.insert(id, total);
        }
        assert_eq!(
            counts[root],
            catalan[length as usize - 1],
            "{length} tokens"
        );
    }
}

/// On `a`, move from state 0 to each of `width` states. All of them loop on
/// a second `a`, so no two can share a stack top.
fn wide_shift_table(width: usize) -> ParseTable {
    let fan = (1..=width).map(|state| Action::Shift(StateId(state as u16)));
    let mut action_table = vec![vec![
        vec![Action::Accept],
        vec![Action::Fork(fan.collect())],
    ]];
    for state in 1..=width {
        action_table.push(vec![
            vec![Action::Accept],
            vec![Action::Shift(StateId(state as u16))],
        ]);
    }
    ParseTable {
        state_count: width + 1,
        symbol_count: 2,
        symbol_to_index: BTreeMap::from([(SymbolId(0), 0), (SymbolId(1), 1)]),
        start_symbol: SymbolId(1),
        index_to_symbol: vec![SymbolId(0), SymbolId(1)],
        action_table,
        goto_table: vec![vec![]; width + 1],
        ..Default::default()
    }
}

#[test]
fn distinct_live_states_hit_the_active_stack_limit() {
    let table = wide_shift_table(Driver::MAX_ACTIVE_STACKS);
    assert!(
        Driver::new(&table).parse_tokens([(1, 0, 1)]).is_ok(),
        "the bound itself is allowed"
    );

    let table = wide_shift_table(Driver::MAX_ACTIVE_STACKS + 1);
    let mut driver = Driver::new(&table);
    assert_eq!(driver.active_stack_limit_failure(), None);
    let err = match driver.parse_tokens([(1, 0, 1)]) {
        Ok(_) => panic!("too many live states should trip the active stack guard"),
        Err(err) => err,
    };
    assert!(
        err.to_string().contains("active stack limit"),
        "unexpected error: {err}"
    );
    assert_eq!(driver.active_stack_limit_failure(), Some((1, 1024)));
    let other = Driver::new(&table);
    assert_eq!(other.active_stack_limit_failure(), None);
    // Every parse clears the previous refusal, even one that also fails.
    assert!(driver.parse_tokens([(1, 2, 1)]).is_err());
    assert_eq!(driver.active_stack_limit_failure(), None);

    let word = |input: &str, pos: usize, _| {
        (pos < input.len()).then_some(adze_glr_core::ts_lexer::NextToken {
            kind: 1,
            start: pos as u32,
            end: pos as u32 + 2,
        })
    };
    let failed = driver.parse_streaming("λ", word, None::<fn(&str, usize, &[bool], _) -> _>);
    assert!(matches!(failed, Err(GlrError::Parse(_))));
    assert_eq!(driver.active_stack_limit_failure(), Some((2, 1024)));
}

#[test]
fn retained_ambiguity_is_bounded() {
    let table = ambiguous_grammar_table().unwrap();
    let a = table
        .grammar
        .tokens
        .iter()
        .find_map(|(&id, token)| (token.name == "a").then_some(u32::from(id.0)))
        .expect("token 'a' should exist");
    let mut driver = Driver::new(&table);
    let result = driver.parse_tokens((0..2_000).map(|i| (a, i, i + 1)));
    assert!(
        matches!(result, Err(GlrError::Parse(reason)) if reason.contains("active stack limit (1048576)"))
    );
    let (byte, limit) = driver.active_stack_limit_failure().expect("limit facts");
    assert_eq!(limit, Driver::MAX_SHARED_LINKS);
    assert!((100..2_000).contains(&byte), "refused at byte {byte}");
}

#[test]
fn token_end_cannot_leak_into_an_empty_streaming_failure() {
    let mut table = cyclic_reduction_table();
    table.action_table[0][0].clear();
    table.action_table[0][1] = vec![Action::Shift(StateId(0))];
    table.start_symbol = SymbolId(2);
    let mut driver = Driver::new(&table);
    let first = driver.parse_tokens([(1, 0, 7)]);
    assert_eq!(driver.input_checkpoint(), 7);
    assert!(
        matches!(first, Err(GlrError::UnexpectedToken(failure)) if failure.found_is_eof && failure.byte_start == 7 && failure.byte_end == 7)
    );
    let second =
        driver.parse_streaming("", |_, _, _| None, None::<fn(&str, usize, &[bool], _) -> _>);
    assert_eq!(driver.input_checkpoint(), 0);
    assert!(
        matches!(second, Err(GlrError::UnexpectedToken(failure)) if failure.found_is_eof && failure.byte_start == 0 && failure.byte_end == 0)
    );
    assert_eq!(driver.active_stack_limit_failure(), None);
}

// ═══════════════════════════════════════════════════════════════════════
// 10. Driver reset / reuse
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn driver_reuse_parses_twice_independently() {
    let table = single_token_table();
    let mut driver = Driver::new(&table);

    let f1 = driver
        .parse_tokens([(1, 0, 1)].iter().copied())
        .expect("first parse");
    let f2 = driver
        .parse_tokens([(1, 0, 5)].iter().copied())
        .expect("second parse");

    // Each parse should return an independent forest.
    let v1 = f1.view();
    let v2 = f2.view();
    assert_eq!(v1.span(v1.roots()[0]).end, 1);
    assert_eq!(v2.span(v2.roots()[0]).end, 5);
}

#[test]
fn driver_reuse_after_error() {
    let table = single_token_table();
    let mut driver = Driver::new(&table);

    // First parse fails.
    let err = driver.parse_tokens(std::iter::empty::<(u32, u32, u32)>());
    assert!(err.is_err());

    // Second parse should still work.
    let ok = driver.parse_tokens([(1, 0, 1)].iter().copied());
    assert!(ok.is_ok(), "driver should be reusable after an error");
}

#[test]
fn test_driver_reuse_when_second_parse_empty_error_at_byte_zero() {
    let table = single_token_table();
    let mut driver = Driver::new(&table);

    driver
        .parse_tokens([(1, 0, 5)].iter().copied())
        .expect("first parse should succeed");

    let result = driver.parse_tokens(std::iter::empty::<(u32, u32, u32)>());
    let err = match result {
        Ok(_) => panic!("empty second parse should fail"),
        Err(err) => err,
    };
    match err {
        GlrError::UnexpectedToken(unexpected) => {
            assert_eq!(unexpected.byte_start, 0);
            assert!(unexpected.found_is_eof);
        }
        other => panic!("expected structured unexpected-token error, got {other:?}"),
    }
}

#[test]
fn driver_reuse_multiple_successes() {
    let table = two_token_table();
    let mut driver = Driver::new(&table);

    for i in 0..5 {
        let start = i * 10;
        let mid = start + 3;
        let end = start + 7;
        let forest = driver
            .parse_tokens([(1, start, mid), (2, mid, end)].iter().copied())
            .unwrap_or_else(|e| panic!("iteration {i} failed: {e}"));
        let view = forest.view();
        assert_eq!(view.span(view.roots()[0]).start, start);
        assert_eq!(view.span(view.roots()[0]).end, end);
    }
}

// ═══════════════════════════════════════════════════════════════════════
// Additional coverage
// ═══════════════════════════════════════════════════════════════════════

#[test]
fn forest_view_kind_returns_start_symbol_for_root() {
    let table = single_token_table();
    let forest = parse_with(&table, &[(1, 0, 1)]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    // The root's kind should be the start symbol (SymbolId(2) == S).
    assert_eq!(
        view.kind(root),
        2, // S = SymbolId(2) → forest_view::SymbolId is u32
        "root kind should be the start symbol"
    );
}

#[test]
fn glr_error_display_lex() {
    let err = GlrError::Lex("bad char".into());
    assert!(err.to_string().contains("bad char"));
}

#[test]
fn glr_error_display_parse() {
    let err = GlrError::Parse("unexpected token".into());
    assert!(err.to_string().contains("unexpected token"));
}

#[test]
fn glr_error_display_other() {
    let err = GlrError::Other("misc".into());
    assert!(err.to_string().contains("misc"));
}

// At either lookahead, reducing the empty rule at state 0 leads directly back
// to 0, and nothing can ever shift or accept. The driver must notice that the
// reductions repeat and report the token.
fn cyclic_reduction_table() -> ParseTable {
    let cycle = vec![Action::Reduce(RuleId(0))];
    make_table(
        vec![vec![cycle.clone(), cycle, vec![], vec![]], vec![vec![]; 4]],
        vec![vec![INV, INV, StateId(0), StateId(1)], vec![INV; 4]],
        vec![ParseRule {
            lhs: SymbolId(2),
            rhs_len: 0,
        }],
        SymbolId(3),
        SymbolId(0),
        2,
    )
}

#[test]
fn reduction_cycle_before_token_is_refused() {
    let table = cyclic_reduction_table();
    let mut driver = Driver::new(&table);
    let result = driver.parse_tokens([(1, 0, 1)]);
    assert!(
        matches!(result, Err(GlrError::UnexpectedToken(failure)) if failure.byte_start == 0 && !failure.found_is_eof)
    );
    assert_eq!(driver.active_stack_limit_failure(), None);
}

#[test]
fn reduction_cycle_in_streaming_lexer_is_refused() {
    use adze_glr_core::ts_lexer::NextToken;
    let table = cyclic_reduction_table();
    let result = Driver::new(&table).parse_streaming(
        "z",
        |_, pos, _| {
            (pos == 0).then_some(NextToken {
                kind: 1,
                start: 0,
                end: 1,
            })
        },
        None::<fn(&str, usize, &[bool], _) -> _>,
    );
    assert!(matches!(result, Err(GlrError::UnexpectedToken(_))));
}

#[test]
fn reduction_cycle_at_eof_is_refused() {
    let result = parse_with(&cyclic_reduction_table(), &[]);
    assert!(matches!(result, Err(GlrError::UnexpectedToken(failure)) if failure.found_is_eof));
}

#[test]
fn reduction_unary_cycle_is_refused_without_stack_growth() {
    let mut table = cyclic_reduction_table();
    // Shift to state 0, then replace its top with the same state forever.
    table.action_table[0][1] = vec![Action::Shift(StateId(0))];
    table.rules[0].rhs_len = 1;
    let mut driver = Driver::new(&table);
    let result = driver.parse_tokens([(1, 0, 1)]);
    assert!(matches!(result, Err(GlrError::UnexpectedToken(failure)) if failure.found_is_eof));
    assert_eq!(driver.active_stack_limit_failure(), None);
}

/// Parse one-letter tokens with a grammar over `a` and `b`.
fn parse_grammar(rules: &[(&str, &[&str])], input: &str) -> Result<Forest, GlrError> {
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_ir::builder::GrammarBuilder;

    let mut builder = GrammarBuilder::new("cycles")
        .token("a", "a")
        .token("b", "b")
        .start("S");
    for (lhs, rhs) in rules {
        builder = builder.rule(lhs, rhs.to_vec());
    }
    let mut grammar = builder.build();
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let tokens: Vec<_> = input
        .char_indices()
        .map(|(at, letter)| {
            let symbol = grammar.find_symbol_by_name(&letter.to_string()).unwrap();
            (u32::from(symbol.0), at as u32, at as u32 + 1)
        })
        .collect();
    Driver::new(&table).parse_tokens(tokens)
}

#[test]
fn hidden_left_recursion_parses() {
    // An empty S can precede S any number of times, one for each later b.
    let rules: [(&str, &[&str]); 3] = [("S", &["S", "S", "b"]), ("S", &["b", "S"]), ("S", &[])];
    let count = |input: &str| trees(&parse_grammar(&rules, input).unwrap()).len();
    assert_eq!(count(""), 1);
    // `b` is `b S` or `S S b`.
    assert_eq!(count("b"), 2);
    let forest = parse_grammar(&rules, &"b".repeat(40)).unwrap();
    assert_eq!(forest.view().span(forest.view().roots()[0]).end, 40);
    assert!(parse_grammar(&rules, "ba").is_err());
}

#[test]
fn infinite_ambiguity_is_refused_only_in_a_complete_parse() {
    // S derives itself through an empty sibling.
    let infinite: [(&str, &[&str]); 3] = [("S", &["S", "S"]), ("S", &["a"]), ("S", &[])];
    let error = parse_grammar(&infinite, "a").err().unwrap().to_string();
    assert!(error.contains("infinitely many parses"), "{error}");

    // Only the b alternative uses the ambiguous empty symbol.
    let unused: [(&str, &[&str]); 4] = [
        ("S", &["E", "b"]),
        ("S", &["a"]),
        ("E", &["E", "E"]),
        ("E", &[]),
    ];
    assert_eq!(trees(&parse_grammar(&unused, "a").unwrap()).len(), 1);
    let error = parse_grammar(&unused, "b").err().unwrap().to_string();
    assert!(error.contains("reduction cycle"), "{error}");
}

#[test]
fn reduction_forks_obey_the_active_stack_limit_before_shift_or_eof() {
    // Empty reductions to 1,025 different symbols reach as many states.
    let width = Driver::MAX_ACTIVE_STACKS + 1;
    let reductions = (0..width).map(|rule| Action::Reduce(RuleId(rule as u16)));
    let cell = vec![Action::Fork(reductions.collect())];
    let mut actions = vec![vec![vec![]; width + 2]; width + 1];
    actions[0][0] = cell.clone();
    actions[0][1] = cell;
    let mut gotos = vec![vec![INV; width + 2]; width + 1];
    let mut rules = Vec::new();
    for index in 0..width {
        gotos[0][index + 2] = StateId(index as u16 + 1);
        rules.push(ParseRule {
            lhs: SymbolId(index as u16 + 2),
            rhs_len: 0,
        });
    }
    let table = make_table(actions, gotos, rules, SymbolId(2), SymbolId(0), 2);
    for input in [vec![], vec![(1, 0, 1)]] {
        let mut driver = Driver::new(&table);
        let result = driver.parse_tokens(input);
        assert!(
            matches!(result, Err(GlrError::Parse(reason)) if reason.contains("active stack limit") && reason.contains("reduction"))
        );
        assert_eq!(driver.active_stack_limit_failure(), Some((0, 1024)));
    }
}

#[test]
fn reduction_revisiting_a_replaced_frame_can_make_progress() {
    // ε → state 1, unary → 2, ε → 1, unary → 3, binary → 4.
    // The two visits to state 1 see different predecessors for the unary GOTO.
    let mut rows = vec![vec![vec![]; 5]; 5];
    for (state, rule) in [0, 1, 0, 2].into_iter().enumerate() {
        rows[state][0].push(Action::Reduce(RuleId(rule)));
    }
    rows[4][0].push(Action::Accept);
    let mut gotos = vec![vec![INV; 5]; 5];
    gotos[0][2] = StateId(1);
    gotos[0][3] = StateId(2);
    gotos[2][2] = StateId(1);
    gotos[2][3] = StateId(3);
    gotos[0][4] = StateId(4);
    let table = make_table(
        rows,
        gotos,
        vec![
            ParseRule {
                lhs: SymbolId(2),
                rhs_len: 0,
            },
            ParseRule {
                lhs: SymbolId(3),
                rhs_len: 1,
            },
            ParseRule {
                lhs: SymbolId(4),
                rhs_len: 2,
            },
        ],
        SymbolId(4),
        SymbolId(0),
        2,
    );
    let forest = parse_with(&table, &[]).unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.kind(root), 4);
    assert_eq!(view.best_children(root).len(), 2);
}

#[test]
fn reduction_long_productive_eof_unwind_is_not_a_cycle() {
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_ir::builder::GrammarBuilder;

    let mut grammar = GrammarBuilder::new("right_recursive")
        .token("z", "z")
        .rule("S", vec!["z", "S"])
        .rule("S", vec![])
        .start("S")
        .build();
    let z = grammar.find_symbol_by_name("z").unwrap().0 as u32;
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let n = 1500;
    let forest = Driver::new(&table)
        .parse_tokens((0..n).map(|i| (z, i, i + 1)))
        .unwrap();
    let view = forest.view();
    let root = view.roots()[0];
    assert_eq!(view.kind(root), u32::from(table.start_symbol.0));
    assert_eq!(view.span(root).start, 0);
    assert_eq!(view.span(root).end, n);
}

#[test]
fn long_unit_chain_is_one_live_stack() {
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_ir::builder::GrammarBuilder;

    let depth = Driver::MAX_ACTIVE_STACKS + 10;
    let names: Vec<String> = (0..=depth).map(|level| format!("S{level}")).collect();
    let mut builder = GrammarBuilder::new("unit_chain")
        .token("z", "z")
        .start("S0");
    for pair in names.windows(2) {
        builder = builder.rule(&pair[0], vec![pair[1].as_str()]);
    }
    let mut grammar = builder.rule(&names[depth], vec!["z"]).build();
    let z = grammar.find_symbol_by_name("z").unwrap().0 as u32;
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let forest = Driver::new(&table).parse_tokens([(z, 0, 1)]).unwrap();
    assert_eq!(trees(&forest).len(), 1);
}

#[test]
fn a_finished_unit_chain_state_is_not_a_live_stack() {
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_ir::builder::GrammarBuilder;

    // One stack can accept at once. The other still follows the chain.
    let depth = Driver::MAX_ACTIVE_STACKS + 10;
    let names: Vec<String> = (0..=depth).map(|level| format!("S{level}")).collect();
    let mut builder = GrammarBuilder::new("chain_and_token")
        .token("z", "z")
        .rule("S0", vec!["z"])
        .start("S0");
    for pair in names.windows(2) {
        builder = builder.rule(&pair[0], vec![pair[1].as_str()]);
    }
    let mut grammar = builder.rule(&names[depth], vec!["z"]).build();
    let z = grammar.find_symbol_by_name("z").unwrap().0 as u32;
    let ff = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
    let table = build_lr1_automaton(&grammar, &ff).unwrap();
    let forest = Driver::new(&table).parse_tokens([(z, 0, 1)]).unwrap();
    assert_eq!(trees(&forest).len(), 2);
}
