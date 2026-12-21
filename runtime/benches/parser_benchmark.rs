//! Lex and parse arithmetic from source, including precedence and nesting.

#[path = "support/arithmetic.rs"]
mod arithmetic;
#[path = "support/fixed.rs"]
mod fixed;

use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

fn expressions(c: &mut Criterion) {
    let fixture = fixed::Fixture::new(arithmetic::grammar());
    let large = (0..100)
        .map(|i| {
            if i > 0 && i % 10 == 0 {
                format!("{i} * 2")
            } else {
                i.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" + ");

    let mut group = c.benchmark_group("runtime_expression");
    for (name, input) in [
        ("parse_simple_expr", "1 + 2 * 3"),
        (
            "parse_complex_expr",
            "1 + 2 * 3 + 4 * (5 + 6) * 7 + 8 * 9 + 10",
        ),
        (
            "parse_deeply_nested",
            "((((((((((1 + 2) * 3) + 4) * 5) + 6) * 7) + 8) * 9) + 10) * 11)",
        ),
        ("parse_large_expr", &large),
    ] {
        fixture.check(input);
        group.bench_function(name, |b| b.iter(|| fixture.parse(black_box(input))));
    }
    group.finish();
}

criterion_group!(benches, expressions);
criterion_main!(benches);
