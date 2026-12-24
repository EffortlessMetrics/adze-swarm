//! Parse a tree and build a document through the pure Rust v4 adapter.
//! The generated-parser benchmarks live in the adze-benchmarks package.

#[path = "support/arithmetic.rs"]
mod arithmetic;

use adze::parser_v4::Parser;
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

fn pure_rust(c: &mut Criterion) {
    let grammar = arithmetic::grammar();
    let sets = FirstFollowSets::compute(&grammar).expect("compute FIRST and FOLLOW");
    let table = build_lr1_automaton(&grammar, &sets).expect("build parse table");
    let mut parser = Parser::new(grammar, table, "arithmetic".into());
    let input = "12+(3*4)";

    let (tree, errors) = parser
        .parse_tree_with_error_count(input)
        .expect("parse fixture");
    assert_eq!(errors, 0);
    assert_eq!(tree.start_byte..tree.end_byte, 0..input.len());
    let document = parser.parse_document(input).expect("build document");
    assert!(document.diagnostics().is_empty());
    assert_eq!(document.source_text(), input);
    assert!(!document.tree().has_errors());
    assert_eq!(document.tree().root().kind_id(), tree.symbol_id);
    assert_eq!(document.tree().root().byte_range(), 0..input.len());

    c.bench_function("runtime_v4/parse_tree", |b| {
        b.iter(|| {
            let (root, errors) = parser
                .parse_tree_with_error_count(black_box(input))
                .expect("parse fixture");
            assert_eq!(errors, 0);
            root
        });
    });
    c.bench_function("runtime_v4/parse_document", |b| {
        b.iter(|| {
            let doc = parser
                .parse_document(black_box(input))
                .expect("build document");
            assert!(doc.diagnostics().is_empty());
            doc
        });
    });
}

criterion_group!(benches, pure_rust);
criterion_main!(benches);
