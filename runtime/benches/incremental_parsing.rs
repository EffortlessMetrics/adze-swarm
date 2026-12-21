//! Delete one letter, retaining any whitespace around it.

#[path = "support/edits.rs"]
mod edits;

use adze_ir::builder::GrammarBuilder;
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};

fn input(size: usize) -> String {
    vec!["a"; size].join(" ")
}

fn deletions(c: &mut Criterion) {
    let grammar = GrammarBuilder::new("letters")
        .token("LETTER", "a")
        .rule("source_file", vec!["source_file", "LETTER"])
        .rule("source_file", vec!["LETTER"])
        .start("source_file")
        .build();
    let fixture = edits::Fixture::new(grammar);
    let mut group = c.benchmark_group("runtime_spaced_letters");
    group.sample_size(10);
    for size in [10, 50, 100, 500] {
        fixture.bench(
            &mut group,
            &input(size),
            size / 2,
            "",
            Some(BenchmarkId::new("initial_parse", size)),
            ("delete_fallback", size),
        );
    }
    group.finish();

    let size = 100;
    let source = input(size);
    let mut locations = c.benchmark_group("runtime_delete_location");
    locations.sample_size(10);
    for (label, index) in [("start", 0), ("middle", size / 2), ("end", size - 1)] {
        fixture.bench(
            &mut locations,
            &source,
            index,
            "",
            None,
            ("delete_fallback", label),
        );
    }
    locations.finish();
}

criterion_group!(benches, deletions);
criterion_main!(benches);
