//! Classification: projection
//! Status: active
//! CI coverage: criterion-smoke.yml benchmark compile check (compile-only),
//!   pure-rust-ci.yml dispatch-only benchmark compile check (compile-only)
//!
//! Advisory projection benchmark for fixture-backed document surfaces.
//!
//! The lifecycle group separates the document costs #1068 asks to keep
//! apart: typed parsing without a document, document construction,
//! traversal of every node and edge, cloning a handle, and releasing the
//! last handle. The source line index is internal to construction and has
//! no public entry point, so it is not timed on its own here.
//!
//! This bench intentionally stays compile-only in ordinary CI. Runtime
//! measurements are manual or scheduled evidence under ADZE-SPEC-0014.

use adze::document::{AdzeDocument, NodeId};
use adze_example::arithmetic::grammar::{self, Expression};
use criterion::{BatchSize, BenchmarkId, Criterion, criterion_group, criterion_main};
use std::hint::black_box;

const ARITH_SMALL: &str = include_str!("../fixtures/arithmetic/small.expr");
const ARITH_MEDIUM: &str = include_str!("../fixtures/arithmetic/medium.expr");
const ARITH_LARGE: &str = include_str!("../fixtures/arithmetic/large.expr");

/// Visit every node by id and every outgoing edge once.
fn traverse(document: &AdzeDocument) -> usize {
    let tree = document.tree();
    let mut visited = 0;
    for index in 0..tree.node_count() {
        let node = tree
            .node(NodeId::new(index))
            .expect("every id below node_count resolves");
        visited += 1 + node.child_edges().filter_map(|edge| edge.child()).count();
        black_box((node.byte_range(), node.point_range(), node.parent()));
    }
    visited
}

fn benchmark_document_projection(c: &mut Criterion) {
    let fixtures = [
        ("small", ARITH_SMALL),
        ("medium", ARITH_MEDIUM),
        ("large", ARITH_LARGE),
    ];

    for (label, source) in fixtures {
        assert!(
            grammar::parse(source).is_ok(),
            "fixture {label} must parse before benchmarking projections"
        );
        assert!(
            grammar::parse_document(source).is_ok(),
            "fixture {label} must produce an AdzeDocument before benchmarking projections"
        );
    }

    let mut parse_document = c.benchmark_group("document_projection_parse_document");
    for (label, source) in fixtures {
        parse_document.bench_with_input(
            BenchmarkId::new("parse_document", label),
            source,
            |b, source| {
                b.iter(|| {
                    black_box(
                        grammar::parse_document(black_box(source))
                            .expect("fixture must produce a document"),
                    );
                });
            },
        );
    }
    parse_document.finish();

    let documents = fixtures
        .into_iter()
        .map(|(label, source)| {
            (
                label,
                grammar::parse_document(source).expect("fixture must produce a document"),
            )
        })
        .collect::<Vec<_>>();

    let mut projections = c.benchmark_group("document_projection_views");
    for (label, document) in &documents {
        projections.bench_with_input(
            BenchmarkId::new("typed_ast", label),
            document,
            |b, document| {
                b.iter(|| {
                    black_box(
                        document
                            .ast::<Expression>()
                            .expect("fixture document must project to typed AST"),
                    );
                });
            },
        );

        projections.bench_with_input(BenchmarkId::new("json", label), document, |b, document| {
            b.iter(|| {
                black_box(document.to_json_value());
            });
        });
    }
    projections.finish();

    let mut lifecycle = c.benchmark_group("document_lifecycle");
    for (label, source) in fixtures {
        lifecycle.bench_with_input(
            BenchmarkId::new("typed_parse_without_document", label),
            source,
            |b, source| {
                b.iter(|| black_box(grammar::parse(black_box(source)).expect("fixture parses")));
            },
        );
        // Construction returns the document to Criterion, which drops it
        // outside the timed section.
        lifecycle.bench_with_input(BenchmarkId::new("construct", label), source, |b, source| {
            b.iter_with_large_drop(|| {
                grammar::parse_document(black_box(source)).expect("fixture must produce a document")
            });
        });
        lifecycle.bench_with_input(
            BenchmarkId::new("drop_last_handle", label),
            source,
            |b, source| {
                b.iter_batched(
                    || grammar::parse_document(source).expect("fixture must produce a document"),
                    drop,
                    BatchSize::LargeInput,
                );
            },
        );
    }
    for (label, document) in &documents {
        lifecycle.bench_with_input(
            BenchmarkId::new("traverse_nodes_and_edges", label),
            document,
            |b, document| b.iter(|| black_box(traverse(black_box(document)))),
        );
        lifecycle.bench_with_input(
            BenchmarkId::new("clone_and_drop_handle", label),
            document,
            |b, document| b.iter(|| drop(black_box(document.clone()))),
        );
    }
    lifecycle.finish();
}

criterion_group!(benches, benchmark_document_projection);
criterion_main!(benches);
