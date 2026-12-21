//! Replace one number in a sum. Widening the number needs a full reparse.

#[path = "support/arithmetic.rs"]
mod arithmetic;
#[path = "support/edits.rs"]
mod edits;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};

fn sum(size: usize) -> String {
    (0..size)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(" + ")
}

fn arithmetic_edits(c: &mut Criterion) {
    let fixture = edits::Fixture::new(arithmetic::grammar());
    let mut group = c.benchmark_group("runtime_arithmetic");
    group.sample_size(20);
    for size in [10, 50, 100] {
        // Operators alternate with numbers in the token stream.
        fixture.bench(
            &mut group,
            &sum(size),
            2 * (size / 2),
            "999",
            Some(BenchmarkId::new("initial_parse", size)),
            ("widen_fallback", size),
        );
    }
    group.finish();

    let size = 50;
    let source = sum(size);
    let mut locations = c.benchmark_group("runtime_arithmetic_location");
    locations.sample_size(20);
    for (label, index) in [("start", 0), ("middle", size / 2), ("end", size - 1)] {
        fixture.bench(
            &mut locations,
            &source,
            2 * index,
            "999",
            None,
            ("widen_fallback", label),
        );
    }
    locations.finish();
}

criterion_group!(benches, arithmetic_edits);
criterion_main!(benches);
