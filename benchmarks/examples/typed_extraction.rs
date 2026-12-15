//! Advisory cost of building a typed value versus parsing a complete input.
//! See docs/status/PERFORMANCE.md for the fixtures and measurement limits.

use adze::Extract;
use adze_example::{repetitions::grammar as list, typed_ast_contract::mixed};
use std::hint::black_box;
use std::time::Instant;

// On Linux count scheduled time on this thread, even on a busy machine.
// Report the clock used so a missing procfs cannot silently change units.
fn scheduled_ns() -> Option<u128> {
    std::thread::yield_now();
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn measure<T>(name: &str, iterations: usize, mut task: impl FnMut() -> T) {
    for _ in 0..100 {
        black_box(task());
    }
    let start = scheduled_ns();
    let timer = Instant::now();
    for _ in 0..iterations {
        black_box(task());
    }
    let wall = timer.elapsed().as_nanos();
    let (clock, elapsed) = match start.and_then(|t| scheduled_ns()?.checked_sub(t)) {
        Some(ns) if ns > 0 => ("thread", ns),
        _ => ("wall", wall),
    };
    println!(
        "{name} {} ns/op ({clock}, n={iterations})",
        elapsed / iterations as u128
    );
}

fn main() {
    for depth in [0, 16, 128] {
        let source = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        let document = mixed::parse_document(&source).unwrap();
        let mut parser = adze::pure_parser::Parser::new();
        parser.set_language(mixed::language()).unwrap();
        let root = parser.parse_string(&source).root.unwrap();
        let extract = || {
            <mixed::Expr as Extract<_>>::try_extract(
                Some(black_box(&root)),
                black_box(source.as_bytes()),
                0,
                None,
            )
            .unwrap()
        };
        let value = extract();
        assert_eq!(value, mixed::parse(&source).unwrap());
        assert_eq!(value, document.ast::<mixed::Expr>().unwrap());
        let n = 30_000 / (depth + 1);
        measure(&format!("extract-{depth}"), n * 20, extract);
        measure(&format!("ast-{depth}"), n * 10, || {
            document.ast::<mixed::Expr>().unwrap()
        });
        measure(&format!("parse-{depth}"), n / 3, || {
            mixed::parse(black_box(&source)).unwrap()
        });
    }
    let source = (0..128)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let document = list::parse_document(&source).unwrap();
    for list in [
        document.ast::<list::NumberList>().unwrap(),
        list::parse(&source).unwrap(),
    ] {
        assert_eq!(list.numbers.value.len(), 128);
        for (value, item) in (0..128).zip(&list.numbers.value) {
            assert_eq!(item.value, value);
            assert_eq!(
                source.get(item.span.0..item.span.1),
                Some(value.to_string().as_str())
            );
        }
    }
    measure("list-ast", 2_000, || {
        document.ast::<list::NumberList>().unwrap()
    });
    measure("list-parse", 180, || {
        list::parse(black_box(&source)).unwrap()
    });
}
