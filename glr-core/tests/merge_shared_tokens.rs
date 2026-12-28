//! Merged states must not change the token that several stacks share (#928).
use adze_glr_core::driver::BranchExternalScanner;
use adze_glr_core::ts_lexer::NextToken;
use adze_glr_core::{
    Driver, ExternalScannerSnapshot, FirstFollowSets, LexMode, LexicalInterference, ParseTable,
    StepPrecedences, build_lr1_automaton_with_steps,
};
use adze_ir::{Grammar, StateId, SymbolId, builder::GrammarBuilder};

/// `s = u m "a" | "q" m "bc" | v w "b" "c"`, with `u = v = "p"` and
/// `m = w = "n"`.
///
/// After `pn` one stack needs `a` and the other needs `b`. The state after
/// `qn` only differs from the first in its lookahead `bc`. Joining the two
/// offers `bc` after `pn`, which takes the text that the other stack needs.
fn grammar() -> Grammar {
    GrammarBuilder::new("shared")
        .token("p", "p")
        .token("q", "q")
        .token("n", "n")
        .token("a", "a")
        .token("b", "b")
        .token("c", "c")
        .token("bc", "bc")
        .rule("s", vec!["u", "m", "a"])
        .rule("s", vec!["q", "m", "bc"])
        .rule("s", vec!["v", "w", "b", "c"])
        .rule("u", vec!["p"])
        .rule("v", vec!["p"])
        .rule("m", vec!["n"])
        .rule("w", vec!["n"])
        .start("s")
        .build()
}

fn token(grammar: &Grammar, name: &str) -> SymbolId {
    let mut tokens = grammar.tokens.iter();
    *tokens.find(|(_, token)| token.name == name).unwrap().0
}

fn build(grammar: &Grammar, interference: &LexicalInterference) -> ParseTable {
    let sets = FirstFollowSets::compute(grammar).unwrap();
    build_lr1_automaton_with_steps(grammar, &sets, &StepPrecedences::default(), interference)
        .unwrap()
}

/// Returns the first external token without a width wherever it fits.
struct Empty(SymbolId);
impl BranchExternalScanner for Empty {
    fn snapshot(&self) -> Option<ExternalScannerSnapshot> {
        Some(ExternalScannerSnapshot::empty())
    }
    fn restore(&mut self, _: &ExternalScannerSnapshot) -> bool {
        true
    }
    fn scan(&mut self, _: &str, at: usize, valid: &[bool], _: LexMode) -> Option<NextToken> {
        valid[0].then_some(NextToken {
            kind: self.0.0.into(),
            start: at as u32,
            end: at as u32,
        })
    }
}

/// Whether `text` parses without a repair. Each mode returns the longest
/// token that its states accept, as a generated lexer does.
fn accepts(grammar: &Grammar, table: &ParseTable, text: &str) -> bool {
    let lexer = |input: &str, at: usize, mode: LexMode| {
        let accepted = |symbol: SymbolId| {
            (0..table.state_count).any(|state| {
                let state = StateId(state as u16);
                table.lex_mode(state) == mode && !table.actions(state, symbol).is_empty()
            })
        };
        grammar
            .tokens
            .iter()
            .filter(|(symbol, token)| input[at..].starts_with(&token.name) && accepted(**symbol))
            .max_by_key(|(_, token)| token.name.len())
            .map(|(symbol, token)| NextToken {
                kind: symbol.0.into(),
                start: at as u32,
                end: (at + token.name.len()) as u32,
            })
    };
    let mut externals = grammar.externals.iter();
    let mut scanner = externals.next().map(|token| Empty(token.symbol_id));
    Driver::new(table)
        .parse_streaming_with_branch_scanner(text, lexer, scanner.as_mut())
        .is_ok_and(|forest| {
            let view = forest.view();
            let mut pending = view.roots().to_vec();
            let one_tree = pending.len() == 1;
            while let Some(node) = pending.pop() {
                let meta = view.error_meta(node);
                if meta.missing || meta.is_error {
                    return false;
                }
                pending.extend(view.best_children(node));
            }
            one_tree
        })
}

#[test]
fn a_merged_state_does_not_take_text_from_another_stack() {
    let grammar = grammar();
    let (b, bc) = (token(&grammar, "b"), token(&grammar, "bc"));
    let unaware = build(&grammar, &LexicalInterference::new());
    // The lexer facts are directed: `bc` takes text from `b`, never the reverse.
    let aware = build(&grammar, &[(bc, b)].into());

    // Without the lexical facts the states join and the valid input fails.
    assert!(!accepts(&grammar, &unaware, "pnbc"));
    assert_eq!(aware.state_count, unaware.state_count + 1);
    for text in ["pna", "qnbc", "pnbc"] {
        assert!(accepts(&grammar, &aware, text), "{text}");
    }
    for text in ["qna", "qnb", "pnb"] {
        assert!(!accepts(&grammar, &aware, text), "{text}");
    }
}

/// Like `grammar`, but one stack reads `>>` where the other reads `>` twice.
/// They lex together again after it, although different tokens led there.
#[test]
fn a_merged_state_does_not_take_text_after_a_split_operator() {
    let mut builder = GrammarBuilder::new("split");
    for token in ["p", "q", "n", "a", "b", "c", "bc", ">", ">>"] {
        builder = builder.token(token, token);
    }
    let grammar = builder
        .rule("s", vec!["u", "n", "m", "a"])
        .rule("s", vec!["q", "n", "m", "bc"])
        .rule("s", vec!["v", "n", ">", "w", "b", "c"])
        .rule("u", vec!["p"])
        .rule("v", vec!["p"])
        .rule("m", vec![">>"])
        .rule("w", vec![">"])
        .start("s")
        .build();
    let (b, bc) = (token(&grammar, "b"), token(&grammar, "bc"));
    let unaware = build(&grammar, &LexicalInterference::new());
    let aware = build(&grammar, &[(bc, b)].into());

    assert!(!accepts(&grammar, &unaware, "pn>>bc"));
    for text in ["pn>>a", "qn>>bc", "pn>>bc"] {
        assert!(accepts(&grammar, &aware, text), "{text}");
    }
    for text in ["qn>>a", "qn>>b", "pn>>b"] {
        assert!(!accepts(&grammar, &aware, text), "{text}");
    }
}

/// Like `grammar`, but `m` ends with a token without a width from a scanner.
/// The stack that shifted it lexes together with one that did not move.
#[test]
fn a_merged_state_does_not_take_text_after_a_scanner_token() {
    let mut builder = GrammarBuilder::new("scanned");
    for token in ["p", "q", "n", "a", "b", "c", "bc"] {
        builder = builder.token(token, token);
    }
    let grammar = builder
        .external("e")
        .rule("s", vec!["u", "m", "a"])
        .rule("s", vec!["q", "m", "bc"])
        .rule("s", vec!["v", "w", "b", "c"])
        .rule("u", vec!["p"])
        .rule("v", vec!["p"])
        .rule("m", vec!["n", "e"])
        .rule("w", vec!["n"])
        .start("s")
        .build();
    let (b, bc) = (token(&grammar, "b"), token(&grammar, "bc"));
    let unaware = build(&grammar, &LexicalInterference::new());
    let aware = build(&grammar, &[(bc, b)].into());

    assert!(!accepts(&grammar, &unaware, "pnbc"));
    for text in ["pna", "qnbc", "pnbc"] {
        assert!(accepts(&grammar, &aware, text), "{text}");
    }
    for text in ["qna", "qnb", "pnb"] {
        assert!(!accepts(&grammar, &aware, text), "{text}");
    }
}
