//! Single-token edit fixtures. Lexing, the old parse, correctness checks and
//! dropping the parser stay outside the timed edit.

use adze::{
    glr_incremental::{ForestNode, GLREdit, GLRToken, IncrementalGLRParser},
    glr_lexer::GLRLexer,
};
use adze_glr_core::{FirstFollowSets, ParseTable, build_lr1_automaton};
use adze_ir::Grammar;
use criterion::{BatchSize, BenchmarkGroup, BenchmarkId, measurement::WallTime};
use std::{hint::black_box, sync::Arc};

pub struct Fixture {
    grammar: Grammar,
    table: ParseTable,
}

impl Fixture {
    pub fn new(grammar: Grammar) -> Self {
        let sets = FirstFollowSets::compute(&grammar).expect("compute FIRST and FOLLOW");
        let table = build_lr1_automaton(&grammar, &sets).expect("build parse table");
        Self { grammar, table }
    }

    fn parser(&self) -> IncrementalGLRParser {
        IncrementalGLRParser::new(self.grammar.clone(), self.table.clone())
    }

    fn tokens(&self, input: &str) -> Vec<GLRToken> {
        let mut lexer = GLRLexer::new(&self.grammar, input.to_owned()).expect("build lexer");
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

    pub fn bench(
        &self,
        group: &mut BenchmarkGroup<'_, WallTime>,
        source: &str,
        at: usize,
        replacement: &str,
        initial: Option<BenchmarkId>,
        (operation, parameter): (&str, impl std::fmt::Display),
    ) {
        let original = self.tokens(source);
        // Verify the position reported by Criterion independently of the
        // index supplied by the caller. Sums have a '+' between numbers.
        let stride = if operation == "widen" { 2 } else { 1 };
        let size = original.len().div_ceil(stride);
        let expected = match parameter.to_string().as_str() {
            "start" => 0,
            "end" => size - 1,
            "middle" => size / 2,
            count => {
                assert_eq!(count, size.to_string());
                size / 2
            }
        };
        assert_eq!(at, expected * stride, "{operation}/{parameter}");

        let old_range = original[at].start_byte..original[at].end_byte;
        let mut updated = source.to_owned();
        updated.replace_range(old_range.clone(), replacement);
        assert_ne!(updated, source);

        // Re-lex the actual edit so the unchanged suffix has the new offsets.
        let tokens = self.tokens(&updated);
        // Derive the expected path from the benchmark name, independently
        // of the replacement. Swapping two inputs must fail before timing.
        let same_layout = match operation {
            "replace_reuse" => {
                assert_eq!(replacement.len(), old_range.len());
                true
            }
            "widen" => {
                assert!(replacement.len() > old_range.len());
                false
            }
            "delete" => {
                assert!(replacement.is_empty());
                false
            }
            _ => panic!("unknown edit operation {operation}"),
        };
        let edited = BenchmarkId::new(operation, parameter);
        let new_tokens = if operation == "delete" {
            assert_eq!(tokens.len() + 1, original.len());
            vec![]
        } else {
            assert_eq!(tokens.len(), original.len());
            assert_eq!(tokens[at].text, replacement.as_bytes());
            assert_eq!(tokens[at].symbol, original[at].symbol);
            vec![tokens[at].clone()]
        };
        let edit = GLREdit {
            old_range,
            new_text: replacement.as_bytes().to_vec(),
            old_token_range: at..at + 1,
            new_tokens,
            old_tokens: original,
            // Each batch seeds the same parser with its own previous forest.
            old_forest: None,
        };
        let edits = std::slice::from_ref(&edit);
        let seed = || {
            let mut parser = self.parser();
            let before = parser
                .parse_incremental(&edit.old_tokens, &[])
                .expect("parse original");
            (parser, before)
        };

        let (mut parser, before) = seed();
        let fresh = self
            .parser()
            .parse_incremental(&tokens, &[])
            .expect("parse changed input from scratch");
        let after = parser
            .parse_incremental(&tokens, edits)
            .expect("apply edit");
        check_terminals(&before, &edit.old_tokens);
        check_terminals(&fresh, &tokens);
        check_terminals(&after, &tokens);
        assert_eq!(after.symbol, fresh.symbol);
        assert_eq!(after.byte_range, fresh.byte_range);
        let status = parser.last_parse_status();
        assert_eq!(
            status.invalidated_ranges,
            std::slice::from_ref(&edit.old_range)
        );
        // Another layout keeps the tokens before the edit, so an edit to the
        // first token keeps none.
        let reused = same_layout || at > 0;
        assert_eq!(status.full_reparse_fallback, !reused);
        assert_eq!(status.reused_node_count > 0, reused);
        assert_eq!(Arc::ptr_eq(&before, &after), same_layout);

        if let Some(id) = initial {
            group.bench_function(id, |b| {
                b.iter_batched_ref(
                    || self.parser(),
                    |p| {
                        p.parse_incremental(black_box(&edit.old_tokens), &[])
                            .expect("parse original")
                    },
                    BatchSize::LargeInput,
                );
            });
        }
        group.bench_function(edited, |b| {
            b.iter_batched_ref(
                seed,
                |(p, _before)| {
                    p.parse_incremental(black_box(&tokens), black_box(edits))
                        .expect("apply edit")
                },
                BatchSize::LargeInput,
            );
        });
    }
}

fn check_terminals(root: &ForestNode, tokens: &[GLRToken]) {
    assert_eq!(root.token_range, 0..tokens.len());
    let mut next = tokens.iter().enumerate();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        assert_eq!(node.alternatives.len(), 1);
        let children = &node.alternatives[0].children;
        if children.is_empty() {
            let (i, t) = next.next().expect("extra terminal");
            assert_eq!(node.symbol, t.symbol);
            assert_eq!(node.byte_range, t.start_byte..t.end_byte);
            assert_eq!(node.token_range, i..i + 1);
        } else {
            stack.extend(children.iter().rev().map(Arc::as_ref));
        }
    }
    assert!(next.next().is_none(), "missing terminal");
}
