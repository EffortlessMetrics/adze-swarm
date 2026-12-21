//! First edit with no saved forest. Run with
//! `cargo run -p adze --example glr_incremental_simple --features experimental_examples,incremental_glr`.

use adze::glr_incremental::{GLREdit, GLRToken, IncrementalGLRParser};
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::builder::GrammarBuilder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let grammar = GrammarBuilder::new("word")
        .token("WORD", "adze")
        .rule("source_file", vec!["WORD"])
        .start("source_file")
        .try_build()?;
    let table = build_lr1_automaton(&grammar, &FirstFollowSets::compute(&grammar)?)?;

    // The application supplies the complete token stream for the new source.
    // Here the grammar has one literal token, so we can construct it directly.
    let word = b"adze";
    let tokens = [GLRToken {
        symbol: *grammar.tokens.keys().next().ok_or("missing WORD token")?,
        text: word.to_vec(),
        start_byte: 0,
        end_byte: word.len(),
    }];
    let edit = GLREdit {
        old_range: 0..0,
        new_text: word.to_vec(),
        old_token_range: 0..0,
        new_tokens: tokens.to_vec(),
        old_tokens: vec![],
        old_forest: None,
    };

    let mut parser = IncrementalGLRParser::new(grammar, table);
    let forest = parser.parse_incremental(&tokens, &[edit])?;
    let status = parser.last_parse_status();
    assert_eq!(forest.byte_range, 0..word.len());
    assert!(status.full_reparse_fallback);
    assert_eq!(status.reused_node_count, 0);
    println!(
        "Inserted adze at byte 0. Parsed bytes {:?} with a full reparse ({})",
        forest.byte_range,
        status.fallback_reason.ok_or("missing fallback reason")?
    );
    Ok(())
}
