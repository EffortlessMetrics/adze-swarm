//! Edit a fixed-token GLR input twice and inspect the status of each attempt.
//! `cargo run -p adze --example glr_incremental_demo --features experimental_examples,incremental_glr`

use adze::{
    glr_incremental::{GLREdit, GLRToken, IncrementalGLRParser},
    glr_lexer::GLRLexer,
};
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, builder::GrammarBuilder};

fn tokenize(grammar: &Grammar, input: &str) -> Result<Vec<GLRToken>, String> {
    let mut lexer = GLRLexer::new(grammar, input.to_owned())?;
    let tokens = lexer.tokenize_all();
    if let Some((start, end)) = lexer.invalid_span() {
        return Err(format!("Unexpected input at bytes {start}..{end}"));
    }
    Ok(tokens
        .into_iter()
        .map(|token| GLRToken {
            symbol: token.symbol_id,
            text: token.text.into_bytes(),
            start_byte: token.byte_offset,
            end_byte: token.byte_offset + token.byte_length,
        })
        .collect())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let grammar = GrammarBuilder::new("letters")
        .token("LETTER", "/[a-z]/")
        .rule("source_file", vec!["source_file", "LETTER"])
        .rule("source_file", vec!["LETTER"])
        .start("source_file")
        .try_build()?;
    let table = build_lr1_automaton(&grammar, &FirstFollowSets::compute(&grammar)?)?;
    let mut parser = IncrementalGLRParser::new(grammar.clone(), table);

    let initial = tokenize(&grammar, "a b c")?;
    let before = parser.parse_incremental(&initial, &[])?;
    println!("a b c  {:?}", parser.last_parse_status());

    // The middle letter changes, but each token keeps its kind and byte span.
    let replaced = tokenize(&grammar, "a x c")?;
    let replace = GLREdit {
        old_range: 2..3,
        new_text: b"x".to_vec(),
        old_token_range: 1..2,
        new_tokens: vec![replaced[1].clone()],
        old_tokens: initial,
        old_forest: Some(before),
    };
    let middle = parser.parse_incremental(&replaced, &[replace])?;
    let status = parser.last_parse_status();
    assert!(!status.full_reparse_fallback);
    assert!(status.reused_node_count > 0);
    println!("a x c  {status:?}");

    // The second edit starts from the revised input.
    // Adding a token changes the layout, so only the tokens before it are kept.
    let appended = tokenize(&grammar, "a x c d")?;
    let append = GLREdit {
        old_range: 5..5,
        new_text: b" d".to_vec(),
        old_token_range: 3..3,
        new_tokens: vec![appended[3].clone()],
        old_tokens: replaced,
        old_forest: Some(middle),
    };
    let after = parser.parse_incremental(&appended, &[append])?;
    let status = parser.last_parse_status();
    assert_eq!(after.token_range, 0..4);
    assert_eq!(after.byte_range, 0..7);
    assert!(!status.full_reparse_fallback);
    assert_eq!(status.reused_node_count, 3);
    println!("a x c d  {status:?}");
    Ok(())
}
