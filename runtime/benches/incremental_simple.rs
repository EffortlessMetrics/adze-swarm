//! Compare a fresh parse, a same-width replacement and a deletion.

#[path = "support/edits.rs"]
mod edits;

use adze_ir::builder::GrammarBuilder;
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};

fn middle_edit(c: &mut Criterion) {
    let grammar = GrammarBuilder::new("letters")
        .token("LETTER", "/[ab]/")
        .rule("source_file", vec!["source_file", "LETTER"])
        .rule("source_file", vec!["LETTER"])
        .start("source_file")
        .build();
    let fixture = edits::Fixture::new(grammar);
    let mut group = c.benchmark_group("runtime_letters");
    group.sample_size(10);
    for size in [10, 50, 100] {
        let input = "a".repeat(size);
        fixture.bench(
            &mut group,
            &input,
            size / 2,
            "b",
            Some(BenchmarkId::new("initial", size)),
            ("replace_reuse", size),
        );
        fixture.bench(
            &mut group,
            &input,
            size / 2,
            "",
            None,
            ("delete_fallback", size),
        );
    }
    group.finish();
}

criterion_group!(benches, middle_edit);
criterion_main!(benches);
