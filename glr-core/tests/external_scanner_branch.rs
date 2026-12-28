//! Witness: per-branch external scanner snapshots (#931).
#![cfg(not(feature = "strict-invariants"))]
use adze_glr_core::driver::BranchExternalScanner;
use adze_glr_core::ts_lexer::NextToken;
use adze_glr_core::{
    Action, Driver, ExternalScannerSnapshot, GotoIndexing, LexMode, ParseRule, ParseTable,
    SymbolMetadata,
};
use adze_ir::{Grammar, RuleId, StateId, SymbolId};
use std::collections::BTreeMap;
const INV: StateId = StateId(65535);
fn meta(n: usize) -> Vec<SymbolMetadata> {
    vec![
        SymbolMetadata {
            name: String::new(),
            is_visible: false,
            is_named: false,
            is_supertype: false,
            is_terminal: false,
            is_extra: false,
            is_fragile: false,
            symbol_id: SymbolId(0)
        };
        n
    ]
}
/// Symbols: 0 EOF,1 X(ext),2 Y,3 Z,4 S,5 A,6 B ; token_count=4 (EOF,X,Y,Z), external=3?
/// Grammar: S->A|B, A->X Y, B->X Z. State0 X:[Shift1,Shift2] forks.
fn table() -> ParseTable {
    let rules = vec![
        ParseRule {
            lhs: SymbolId(4),
            rhs_len: 1,
        },
        ParseRule {
            lhs: SymbolId(4),
            rhs_len: 1,
        },
        ParseRule {
            lhs: SymbolId(5),
            rhs_len: 2,
        },
        ParseRule {
            lhs: SymbolId(6),
            rhs_len: 2,
        },
    ];
    // states:0 fork,1 A-next,2 B-next,3 A-done,4 B-done,5 S
    let actions = vec![
        vec![
            vec![],
            vec![Action::Shift(StateId(1)), Action::Shift(StateId(2))],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
        vec![
            vec![],
            vec![],
            vec![Action::Shift(StateId(3))],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
        vec![
            vec![],
            vec![],
            vec![],
            vec![Action::Shift(StateId(4))],
            vec![],
            vec![],
            vec![],
        ],
        vec![
            vec![Action::Reduce(RuleId(2))],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
        vec![
            vec![Action::Reduce(RuleId(3))],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
        vec![
            vec![Action::Accept],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
        vec![
            vec![Action::Reduce(RuleId(0))],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        ], // 6 A->S? goto target state
        vec![
            vec![Action::Reduce(RuleId(1))],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
    ];
    // After reduce A (state3 on EOF) goto from state0 on A=5 -> state6, B=6 -> state7; S=4 ->5
    let gotos = vec![
        vec![INV, INV, INV, INV, StateId(5), StateId(6), StateId(7)],
        vec![INV, INV, INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV, INV, INV],
        vec![INV, INV, INV, INV, INV, INV, INV],
    ];
    let mut lex_modes = vec![
        LexMode {
            lex_state: 0,
            external_lex_state: 0
        };
        8
    ];
    lex_modes[0].external_lex_state = 1;
    lex_modes[1].external_lex_state = 1;
    lex_modes[2].external_lex_state = 2;
    ParseTable {
        action_table: actions,
        goto_table: gotos,
        rules,
        state_count: 8,
        symbol_count: 7,
        symbol_to_index: (0..7u16)
            .map(|i| (SymbolId(i), i as usize))
            .collect::<BTreeMap<_, _>>(),
        index_to_symbol: (0..4u16).map(SymbolId).collect(),
        nonterminal_to_index: [(SymbolId(4), 4), (SymbolId(5), 5), (SymbolId(6), 6)]
            .into_iter()
            .collect(),
        eof_symbol: SymbolId(0),
        start_symbol: SymbolId(4),
        grammar: Grammar::new("t".into()),
        symbol_metadata: meta(7),
        initial_state: StateId(0),
        token_count: 1,
        external_token_count: 3,
        lex_modes,
        extras: vec![],
        dynamic_prec_by_rule: vec![0; 4],
        rule_assoc_by_rule: vec![0; 4],
        alias_sequences: vec![],
        field_names: vec![],
        goto_indexing: GotoIndexing::NonterminalMap,
        field_map: BTreeMap::new(),
        external_scanner_states: vec![],
    }
}
#[derive(Default)]
struct Scanner {
    state: u32,
    log: Vec<(u32, u32)>,
}
impl BranchExternalScanner for Scanner {
    fn snapshot(&self) -> Option<ExternalScannerSnapshot> {
        Some(ExternalScannerSnapshot::new(
            self.state.to_le_bytes().to_vec(),
        ))
    }
    fn restore(&mut self, s: &ExternalScannerSnapshot) -> bool {
        let b = s.as_bytes();
        if b.len() != 4 {
            return false;
        }
        self.state = u32::from_le_bytes(b.try_into().unwrap());
        true
    }
    fn scan(
        &mut self,
        _input: &str,
        pos: usize,
        _valid: &[bool],
        mode: LexMode,
    ) -> Option<NextToken> {
        let before = self.state;
        // pos0: both branches start 0, emit X; branch identity set by mode at next? Actually fork after X:
        // At pos0 set state=1. At pos1, mode1 (branch A top state1) -> emit Y and set 10; mode2 -> emit Z set 20.
        let (kind, after) = if pos == 0 {
            (1, 1)
        } else if mode.external_lex_state == 1 {
            (2, 10)
        } else if mode.external_lex_state == 2 {
            (3, 20)
        } else {
            return None;
        };
        self.state = after;
        self.log.push((before, after));
        Some(NextToken {
            kind,
            start: pos as u32,
            end: (pos + 1) as u32,
        })
    }
}
#[test]
fn two_branches_diverge_scanner_state_without_leakage() {
    let table = table();
    let mut driver = Driver::new(&table);
    let mut scanner = Scanner::default();
    let lexer = |_i: &str, _p: usize, _m: LexMode| -> Option<NextToken> { None };
    let forest = driver
        .parse_streaming_with_branch_scanner("xx", lexer, Some(&mut scanner))
        .expect("one branch must survive and accept");
    assert!(!forest.view().roots().is_empty());
    // At pos1 both branch snapshots (both =1 after X) were restored independently and diverged to 10 and 20.
    assert!(
        scanner.log.contains(&(1, 10)),
        "branch A divergence missing: {:?}",
        scanner.log
    );
    assert!(
        scanner.log.contains(&(1, 20)),
        "branch B divergence missing: {:?}",
        scanner.log
    );
    // The shared scanner must be left at a surviving branch's post-scan
    // state (10 or 20), not a rejected branch's pre-scan state (1).
    assert!(
        matches!(scanner.state, 10 | 20),
        "shared scanner left at non-surviving state {}",
        scanner.state
    );
}

/// Scans `X`, then a zero-width `Y` for the first branch only.
#[derive(Default)]
struct ZeroWidthY(u8);
impl BranchExternalScanner for ZeroWidthY {
    fn snapshot(&self) -> Option<ExternalScannerSnapshot> {
        Some(ExternalScannerSnapshot::new(vec![self.0]))
    }
    fn restore(&mut self, state: &ExternalScannerSnapshot) -> bool {
        self.0 = state.as_bytes()[0];
        true
    }
    fn scan(&mut self, _: &str, pos: usize, _: &[bool], mode: LexMode) -> Option<NextToken> {
        let (kind, end) = match (pos, mode.external_lex_state) {
            (0, _) => (1, 1),
            (1, 1) => (2, 1),
            _ => return None,
        };
        self.0 += 1;
        Some(NextToken {
            kind,
            start: pos as u32,
            end,
        })
    }
}

#[test]
fn zero_width_token_leaves_other_branches_in_place() {
    let table = table();
    // The branch that needs `Z` must neither take the empty `Y` nor vanish
    // because of it. The empty `Y` is also found at the end of the input.
    for (input, root, children) in [("x", 5, [(0, 1), (1, 1)]), ("xz", 6, [(0, 1), (1, 2)])] {
        let lexer = |input: &str, pos: usize, _: LexMode| {
            (input.as_bytes().get(pos) == Some(&b'z')).then_some(NextToken {
                kind: 3,
                start: pos as u32,
                end: pos as u32 + 1,
            })
        };
        let forest = Driver::new(&table)
            .parse_streaming_with_branch_scanner(input, lexer, Some(&mut ZeroWidthY::default()))
            .unwrap_or_else(|error| panic!("{input}: {error}"));
        let view = forest.view();
        assert_eq!(view.roots().len(), 1, "{input}");
        let node = view.best_children(view.roots()[0])[0];
        assert_eq!(view.kind(node), root, "{input}");
        let spans: Vec<_> = view
            .best_children(node)
            .iter()
            .map(|&child| (view.span(child).start, view.span(child).end))
            .collect();
        assert_eq!(spans, children, "{input}");
    }
}

/// Like `ZeroWidthY`, but skips two spaces before the empty `Y`.
#[derive(Default)]
struct PaddedY(ZeroWidthY);
impl BranchExternalScanner for PaddedY {
    fn snapshot(&self) -> Option<ExternalScannerSnapshot> {
        self.0.snapshot()
    }
    fn restore(&mut self, state: &ExternalScannerSnapshot) -> bool {
        self.0.restore(state)
    }
    fn scan(
        &mut self,
        input: &str,
        pos: usize,
        valid: &[bool],
        mode: LexMode,
    ) -> Option<NextToken> {
        let mut token = self.0.scan(input, pos, valid, mode)?;
        if token.start == token.end {
            token.start += 2;
            token.end += 2;
        }
        Some(token)
    }
}

#[test]
fn empty_token_after_padding_leaves_other_branches_in_place() {
    let table = table();
    // The other branch reads a `Z` that starts inside the padding and ends
    // after the empty `Y`. Each branch must be able to win.
    for (input, root, children) in [("x  ", 5, [(0, 1), (3, 3)]), ("x  z", 6, [(0, 1), (1, 4)])] {
        let lexer = |input: &str, pos: usize, mode: LexMode| {
            (mode.external_lex_state == 2 && pos == 1 && input.ends_with('z')).then_some(
                NextToken {
                    kind: 3,
                    start: 1,
                    end: 4,
                },
            )
        };
        let forest = Driver::new(&table)
            .parse_streaming_with_branch_scanner(input, lexer, Some(&mut PaddedY::default()))
            .unwrap_or_else(|error| panic!("{input}: {error}"));
        let view = forest.view();
        assert_eq!(view.roots().len(), 1, "{input}");
        let node = view.best_children(view.roots()[0])[0];
        assert_eq!(view.kind(node), root, "{input}");
        let spans: Vec<_> = view
            .best_children(node)
            .iter()
            .map(|&child| (view.span(child).start, view.span(child).end))
            .collect();
        assert_eq!(spans, children, "{input}");
    }
}

/// Scans `X`, then a `Y` of one byte for the first branch only.
#[derive(Default)]
struct ConsumingY(ZeroWidthY);
impl BranchExternalScanner for ConsumingY {
    fn snapshot(&self) -> Option<ExternalScannerSnapshot> {
        self.0.snapshot()
    }
    fn restore(&mut self, state: &ExternalScannerSnapshot) -> bool {
        self.0.restore(state)
    }
    fn scan(
        &mut self,
        input: &str,
        pos: usize,
        valid: &[bool],
        mode: LexMode,
    ) -> Option<NextToken> {
        let mut token = self.0.scan(input, pos, valid, mode)?;
        token.end = pos as u32 + 1;
        Some(token)
    }
}

#[test]
fn a_branch_does_not_take_a_token_that_its_scanner_declined() {
    let mut table = table();
    // `B` could also use the `Y`, and would win over `A` if it got one.
    table.action_table[2][2] = vec![Action::Shift(StateId(4))];
    table.dynamic_prec_by_rule[3] = 1;
    let lexer = |_: &str, _: usize, _: LexMode| -> Option<NextToken> { None };
    let forest = Driver::new(&table)
        .parse_streaming_with_branch_scanner("xy", lexer, Some(&mut ConsumingY::default()))
        .unwrap();
    let view = forest.view();
    assert_eq!(view.roots().len(), 1);
    let node = view.best_children(view.roots()[0])[0];
    assert_eq!(view.kind(node), 5);
}

#[test]
fn a_scanner_token_does_not_end_other_branches() {
    // `A` gets a `Y` from its scanner where `B` reads a `Z`. Both go on.
    let table = table();
    let lexer = |_: &str, pos: usize, mode: LexMode| {
        (mode.external_lex_state == 2).then_some(NextToken {
            kind: 3,
            start: pos as u32,
            end: pos as u32 + 1,
        })
    };
    let forest = Driver::new(&table)
        .parse_streaming_with_branch_scanner("xz", lexer, Some(&mut ConsumingY::default()))
        .unwrap();
    let view = forest.view();
    let roots = view.roots().iter();
    let kinds: Vec<_> = roots
        .map(|&root| view.kind(view.best_children(root)[0]))
        .collect();
    assert_eq!(kinds, [5, 6]);
}
