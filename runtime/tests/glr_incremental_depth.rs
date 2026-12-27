//! Long input must not overflow a small stack in the incremental GLR parser.

use adze::{
    glr_incremental::{GLREdit, GLRToken, IncrementalGLRParser},
    glr_lexer::GLRLexer,
};
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, builder::GrammarBuilder};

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

#[test]
fn long_chains_do_not_overflow_the_stack() {
    let g = arithmetic();
    let source = format!("1{}", "+1".repeat(20_000));
    let changed = format!("{source}-1");
    let (tokens, more) = (lex(&g, &source), lex(&g, &changed));
    let edit = GLREdit {
        old_range: source.len()..source.len(),
        new_text: b"-1".to_vec(),
        old_token_range: tokens.len()..tokens.len(),
        new_tokens: more[tokens.len()..].to_vec(),
        old_tokens: tokens.clone(),
        old_forest: None,
    };
    let parse = move || {
        let mut p = parser(&g);
        let forest = p.parse_incremental(&tokens, &[]).unwrap();
        let edited = p.parse_incremental(&more, &[edit]).unwrap();
        for (forest, tokens) in [(&forest, &tokens), (&edited, &more)] {
            assert_eq!(forest.token_range, 0..tokens.len());
            assert_eq!(forest.byte_range.end, tokens.len());
        }
        // Dropping both forests and the parser must not recurse either.
    };
    let small = std::thread::Builder::new().stack_size(1 << 20);
    small.spawn(parse).unwrap().join().unwrap();
}
