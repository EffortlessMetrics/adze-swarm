//! Exercise the generated Python parser across edits. Document calls are
//! full parses. Only the separate fixed-token API can reuse a parse forest.
use adze::decoder::{decode_grammar, decode_parse_table};
use adze::document::ParseOutcome;
use adze::glr_incremental::GLREdit;
use adze::{GLRToken, IncrementalGLRParser};
use adze_python::{get_language, grammar as py};
use std::ops::Range;
use std::sync::Arc;

fn tokens(source: &str) -> (Vec<GLRToken>, usize) {
    let doc = py::parse_document(source).unwrap();
    assert_eq!(
        doc.outcome(),
        ParseOutcome::Complete,
        "{source:?} {:?}",
        doc.diagnostics()
    );
    assert_eq!(doc.source_bytes(), source.as_bytes());
    assert_eq!(doc.ast::<py::Module>().unwrap().statements.len(), 1);
    assert_eq!(py::parse(source).unwrap().statements.len(), 1);
    assert_eq!(adze_python::parse(source).unwrap().end_byte(), source.len());
    let grammar = decode_grammar(get_language());
    let mut pending = vec![doc.tree().root()];
    let mut tokens = Vec::new();
    while let Some(node) = pending.pop() {
        if node.is_extra() {
            continue;
        }
        if node.child_count() == 0 && grammar.tokens.contains_key(&node.grammar_id()) {
            let span = node.byte_range();
            tokens.push(GLRToken {
                symbol: node.grammar_id(),
                text: source.as_bytes()[span.clone()].to_vec(),
                start_byte: span.start,
                end_byte: span.end,
            });
        }
        for i in (0..node.child_count()).rev() {
            pending.push(node.child(i).unwrap());
        }
    }
    let mut end = 0;
    for t in &tokens {
        assert!(source[end..t.start_byte].trim().is_empty());
        assert!(t.start_byte < t.end_byte);
        end = t.end_byte;
    }
    assert_eq!(end, source.len());
    let count = doc
        .ambiguities()
        .first()
        .map_or(1, |summary| summary.alternatives.len());
    (tokens, count)
}

fn parser() -> IncrementalGLRParser {
    IncrementalGLRParser::new(
        decode_grammar(get_language()),
        decode_parse_table(get_language()),
    )
}

fn compare(old: &str, range: Range<usize>, replacement: &str, reuse: bool, forks: usize) {
    let mut edited = old.to_owned();
    edited.replace_range(range.clone(), replacement);
    let (old_tokens, _) = tokens(old);
    let (new_tokens, document_forks) = tokens(&edited);
    let streaming = adze::__private::engine_dispatch_for_language(get_language())
        == adze::__private::EngineDispatch::StreamingGlr;
    assert_eq!(document_forks, if streaming { forks } else { 1 });
    let mut incremental = parser();
    let prior = incremental.parse_incremental(&old_tokens, &[]).unwrap();
    let begin = old_tokens.partition_point(|t| t.end_byte <= range.start);
    let finish = old_tokens.partition_point(|t| t.start_byte < range.end);
    let end = new_tokens.partition_point(|t| t.start_byte < range.start + replacement.len());
    let edit = GLREdit {
        old_range: range.clone(),
        new_text: replacement.as_bytes().to_vec(),
        old_token_range: begin..finish,
        new_tokens: new_tokens[begin..end].to_vec(),
        old_tokens,
        old_forest: Some(prior.clone()),
    };
    let result = incremental.parse_incremental(&new_tokens, &[edit]).unwrap();
    let fresh = parser().parse_incremental(&new_tokens, &[]).unwrap();
    let status = incremental.last_parse_status();
    // For these short examples, compare the complete retained subtrees
    // (including every fork, edge, symbol and range) to a new parser.
    assert_eq!(format!("{result:?}"), format!("{fresh:?}"));
    assert_eq!(result.alternatives.len(), forks);
    for alternative in &result.alternatives {
        let mut pending: Vec<_> = alternative.children.iter().rev().collect();
        let mut seen = 0;
        while let Some(node) = pending.pop() {
            let children = &node.alternatives[0].children;
            if children.is_empty() {
                if node.token_range.is_empty() {
                    assert!(node.byte_range.is_empty());
                    assert_eq!(node.token_range, seen..seen);
                } else {
                    let expected = &new_tokens[seen];
                    assert_eq!(node.symbol, expected.symbol);
                    assert_eq!(node.token_range, seen..seen + 1);
                    assert_eq!(node.byte_range, expected.start_byte..expected.end_byte);
                    seen += 1;
                }
            }
            pending.extend(children.iter().rev());
        }
        assert_eq!(seen, new_tokens.len());
    }
    assert_eq!(result.byte_range, 0..edited.len());
    assert_eq!(result.token_range, 0..new_tokens.len());
    assert_eq!(status.invalidated_ranges, [range]);
    assert_eq!(Arc::ptr_eq(&result, &prior), reuse);
    assert_eq!(status.full_reparse_fallback, !reuse);
    assert_eq!(
        status.fallback_reason,
        (!reuse).then_some("token_layout_changed")
    );
    assert_eq!(
        status.reused_node_count,
        if reuse { new_tokens.len() } else { 0 }
    );
}

#[test]
fn test_incremental_edit_simple() {
    compare("x = 1", 5..5, " + 2", false, 1);
}
#[test]
fn test_incremental_edit_into_ambiguity() {
    compare("x = 1", 0..5, "def foo():\n    return 1", false, 3);
}
#[test]
fn test_incremental_edit_multi_line() {
    compare("def foo():\n    return 1", 8..8, "x", false, 3);
}
#[test]
fn test_incremental_glr_fork_tracking() {
    compare("def foo():\n    return 1", 22..23, "2", true, 3);
}
#[test]
fn operator_chain_has_one_reading() {
    compare("x = 1 + 2 * 3 + 4", 16..17, "5", true, 1);
}
#[test]
fn test_incremental_unicode() {
    compare("π = 1", 0..2, "λ", true, 1);
}

#[test]
fn legacy_adapter_refuses_the_conflict() {
    adze_python::register_scanner();
    // This was the only caller in the old ignored edit examples. Its
    // deliberate refusal is separate from the generated parser's success.
    let mut legacy = adze::parser_v4::Parser::from_language(get_language(), "unknown".to_owned());
    let Err(error) = legacy.parse("x = 1") else {
        panic!("legacy path unexpectedly accepted a conflicted table");
    };
    assert!(error.to_string().contains("GLR conflict"), "{error}");
    assert_eq!(legacy.get_glr_stats().total_forks, 0);
}
