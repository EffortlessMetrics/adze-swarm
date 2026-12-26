//! Correctness-first product-path timing runner for #869 receipts.
//!
//! Every fixture is validated (parse, parse_document, typed AST, JSON
//! projection, zero diagnostics) before any timing. Output is one JSON
//! object on stdout; the xtask `perf-receipt --run` command wraps it with
//! environment, commit and CLI-starter evidence. Advisory only: this is
//! not a throughput, memory, Tree-sitter parity or incremental claim.

use adze_benchmarks::perf_timing::{fixture_sha256, summarize_samples};
use adze_example::arithmetic::grammar::{self, Expression};
use std::hint::black_box;
use std::time::Instant;

#[cfg(feature = "product-paths")]
#[path = "../product_cases.rs"]
mod product_cases;
#[cfg(feature = "product-paths")]
#[path = "perf_runner/product_paths.rs"]
mod product_paths;

const SMALL: &str = include_str!("../../fixtures/arithmetic/small.expr");
const MEDIUM: &str = include_str!("../../fixtures/arithmetic/medium.expr");
const LARGE: &str = include_str!("../../fixtures/arithmetic/large.expr");

fn arg_value(args: &[String], name: &str, default: usize) -> usize {
    args.windows(2)
        .find(|w| w[0] == name)
        .and_then(|w| w[1].parse().ok())
        .unwrap_or(default)
}

fn time_iters<F: FnMut()>(warmup: usize, iterations: usize, mut f: F) -> serde_json::Value {
    for _ in 0..warmup {
        f();
    }
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        f();
        samples.push(start.elapsed().as_nanos() as u64);
    }
    let s = summarize_samples(samples.clone()).expect("iterations must be > 0");
    let summary = serde_json::json!({
        "samples": s.samples, "warmup": warmup,
        "min_ns": s.min_ns, "median_ns": s.median_ns,
        "mean_ns": s.mean_ns, "max_ns": s.max_ns,
    });
    #[cfg(feature = "product-paths")]
    {
        let mut summary = summary;
        let deviations = samples.iter().map(|t| t.abs_diff(s.median_ns)).collect();
        summary["mad_ns"] = summarize_samples(deviations).unwrap().median_ns.into();
        summary["samples_ns"] = samples.into();
        summary
    }
    #[cfg(not(feature = "product-paths"))]
    summary
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let warmup = arg_value(&args, "--warmup", 3);
    let iterations = arg_value(&args, "--iterations", 30);
    assert!(iterations > 0, "--iterations must be > 0");

    let fixtures = [("small", SMALL), ("medium", MEDIUM), ("large", LARGE)];
    let mut cases = Vec::new();

    #[cfg(feature = "product-paths")]
    product_paths::check();

    for (label, source) in fixtures {
        // Correctness oracle before timing (SPEC-0014 B1/B5).
        let parsed = grammar::parse(source)
            .unwrap_or_else(|e| panic!("oracle: fixture {label} parse failed: {e:?}"));
        let document = grammar::parse_document(source)
            .unwrap_or_else(|e| panic!("oracle: fixture {label} parse_document failed: {e:?}"));
        assert!(
            document.diagnostics().is_empty(),
            "oracle: fixture {label} must have zero diagnostics, got {:?}",
            document.diagnostics()
        );
        let ast: Expression = document
            .ast()
            .unwrap_or_else(|e| panic!("oracle: fixture {label} typed AST failed: {e:?}"));
        assert_eq!(parsed, ast, "fixture {label} disagrees with document AST");
        let json = document.to_json_value();
        #[cfg(feature = "product-paths")]
        product_paths::check_json(&document, &json);
        assert!(
            json.get("schema").is_some() && json.get("tree").is_some(),
            "oracle: fixture {label} JSON projection must carry schema+tree"
        );
    }

    for (label, source) in fixtures {
        let checksum = fixture_sha256(source.as_bytes());
        let mut push = |surface: &str, timing: serde_json::Value| {
            cases.push(serde_json::json!({
                "surface": surface,
                "fixture": format!("arithmetic/{label}.expr"),
                "fixture_bytes": source.len(),
                "fixture_sha256": checksum,
                "oracle": "parse ok; parse_document ok; zero diagnostics; typed AST ok; JSON schema+tree present",
                "timing": timing,
            }));
        };

        push(
            "parse",
            time_iters(warmup, iterations, || {
                black_box(grammar::parse(black_box(source)).expect("oracle parse"));
            }),
        );
        push(
            "parse_document",
            time_iters(warmup, iterations, || {
                black_box(grammar::parse_document(black_box(source)).expect("oracle document"));
            }),
        );
        let doc = grammar::parse_document(source).expect("oracle document");
        push(
            "typed_ast_projection",
            time_iters(warmup, iterations, || {
                black_box(doc.ast::<Expression>().expect("oracle ast"));
            }),
        );
        push(
            "json_projection",
            time_iters(warmup, iterations, || {
                black_box(doc.to_json_value());
            }),
        );
    }

    #[cfg(feature = "product-paths")]
    let (schema, grammar) = {
        for row in &mut cases {
            row["origin"] = product_cases::LR.into();
        }
        product_paths::measure(warmup, iterations, &mut cases);
        (product_cases::SCHEMA, product_cases::GRAMMAR)
    };
    #[cfg(not(feature = "product-paths"))]
    let (schema, grammar) = (1, "arithmetic (adze-example, pure-rust)");
    println!(
        "{}",
        serde_json::json!({
            "schema": schema,
            "kind": "adze-perf-runner",
            "grammar": grammar,
            "cases": cases,
        })
    );
}
