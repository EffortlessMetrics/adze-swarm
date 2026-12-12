//! Classification: real_parser
//! Status: active
//! CI coverage: criterion-smoke.yml benchmark compile check (compile-only),
//!   pure-rust-ci.yml dispatch-only benchmark compile check (compile-only)
//!
//! Only arithmetic_parsing/parse measures the generated arithmetic parser.
//! These fixtures exercise a typed result with a single expected tree.

use adze_benchmarks::arithmetic::FIXTURES;
use adze_example::arithmetic::grammar::parse;
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use std::hint::black_box;

fn benchmark_real_parsing(c: &mut Criterion) {
    // Criterion may begin sampling immediately on registration. Check all three first.
    for fixture in &FIXTURES {
        fixture.validate();
    }

    let mut group = c.benchmark_group("arithmetic_parsing");
    for fixture in &FIXTURES {
        let id = BenchmarkId::new("parse", fixture.label);
        group.bench_with_input(id, fixture.source, |b, source| {
            b.iter(|| black_box(parse(black_box(source)).expect("fixture must parse")));
        });
    }
    group.finish();
}

// Auxiliary cases only. The strings are already embedded and no I/O occurs.
fn benchmark_fixture_loading(c: &mut Criterion) {
    let [small, _, large] = FIXTURES;
    for fixture in [small, large] {
        c.bench_function(&format!("fixture_loading_{}", fixture.label), |b| {
            b.iter(|| black_box(fixture.source));
        });
    }
}

// Reads a precomputed Result flag without parsing or traversing a tree in the loop.
fn benchmark_parse_validation(c: &mut Criterion) {
    let small_result = parse(FIXTURES[0].source);
    c.bench_function("validate_parse_result", |b| {
        b.iter(|| black_box(small_result.is_ok()));
    });
}

criterion_group!(
    benches,
    benchmark_real_parsing,
    benchmark_fixture_loading,
    benchmark_parse_validation
);
criterion_main!(benches);
