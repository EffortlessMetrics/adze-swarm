//! Pin the distinction between valid syntax and bounded typed values.
//! The former depth-512 abort (#1474), default grammar (#1480) and
//! smallest reproducer all run as ordinary tests, including drop.

#![cfg(all(feature = "pure-rust", feature = "glr", feature = "runtime-e2e"))]

#[path = "support/reliability_harness.rs"]
mod harness;

use adze::document::ParseOutcome;
use harness::{TIME_BOUND, assert_document_invariants};
use std::time::Instant;

use adze::errors::{ParseError, ParseErrorReason};
use adze::extract_budget::TYPED_EXTRACTION_DEPTH_LIMIT as TYPED_SAFE_DEPTH;
use adze_example::{
    lambda_calculus::grammar as lambda,
    typed_ast_contract::{grammar as arithmetic, mixed},
};

/// Structural depth exercised for the flat-document route, whose builder is
/// stack-safe far beyond the typed bound.
const DOCUMENT_SAFE_DEPTH: usize = 4096;

fn nested(depth: usize) -> String {
    format!("{}1{}", "(".repeat(depth), ")".repeat(depth))
}

fn unclosed(depth: usize) -> String {
    format!("{}1", "(".repeat(depth))
}

#[test]
fn test_valid_nesting_within_bound_is_clean_and_exact() {
    let started = Instant::now();
    let depths = [
        1usize,
        2,
        4,
        8,
        16,
        32,
        64,
        128,
        256,
        1023,
        TYPED_SAFE_DEPTH,
    ];
    for depth in depths {
        let source = nested(depth);
        let document = mixed::parse_document(&source)
            .unwrap_or_else(|error| panic!("depth {depth}: document facts: {error:?}"));
        assert_eq!(
            document.outcome(),
            ParseOutcome::Complete,
            "depth {depth}: clean nesting is Complete"
        );
        assert!(
            document.diagnostics().is_empty(),
            "depth {depth}: clean nesting has no diagnostics"
        );
        // Independent exact oracle: `Group` contributes "(" + expr + ")",
        // `Number` is one node, and the document adds one source_file root.
        let want_nodes = 3 * depth + 3;
        assert_eq!(
            document.tree().node_count(),
            want_nodes,
            "depth {depth}: exact node count"
        );
        assert_eq!(
            document.tree().edge_count(),
            want_nodes - 1,
            "depth {depth}: exact edge count"
        );
        assert_eq!(document.tree().root().byte_range(), 0..source.len());
        assert_document_invariants(&document, &source, &format!("mixed:depth-{depth}"));

        // Typed extraction at the recorded safe bound.
        let typed = mixed::parse(&source)
            .unwrap_or_else(|errors| panic!("depth {depth}: typed parse: {errors:?}"));
        assert_eq!(
            format!("{typed:?}"),
            format!("{:?}", document.ast::<mixed::Expr>().unwrap()),
            "depth {depth}: parse() and document.ast() agree"
        );
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < TIME_BOUND,
        "valid nesting campaign took {elapsed:?}"
    );
    eprintln!(
        "w4-receipt nesting-valid depths={} max_typed={TYPED_SAFE_DEPTH} elapsed={elapsed:?}",
        depths.len()
    );
}

#[test]
fn test_unclosed_nesting_returns_clean_structured_error() {
    let started = Instant::now();
    let depths = [1usize, 2, 8, 64, 512, DOCUMENT_SAFE_DEPTH];
    for depth in depths {
        let source = unclosed(depth);
        let document = mixed::parse_document(&source)
            .unwrap_or_else(|error| panic!("depth {depth}: document facts: {error:?}"));
        assert_eq!(
            document.outcome(),
            ParseOutcome::Recovered,
            "depth {depth}: unclosed nesting keeps its open parts"
        );
        assert_eq!(
            document.diagnostics().len(),
            1,
            "depth {depth}: exactly one bounded diagnostic"
        );
        let diagnostic = &document.diagnostics()[0];
        assert_eq!(
            diagnostic.byte_span(),
            source.len()..source.len(),
            "depth {depth}: the missing operand belongs at physical EOF"
        );
        assert_eq!(
            diagnostic.found.as_deref(),
            Some("end of input"),
            "depth {depth}: explicit EOF fact"
        );
        assert_eq!(
            document.tree().root().byte_range(),
            0..source.len(),
            "depth {depth}: root span covers the consumed prefix"
        );
        assert_document_invariants(&document, &source, &format!("mixed:unclosed-{depth}"));

        // The failure path is stack-safe even at 4096 levels: rejection happens
        // before a deep typed value is built.
        let errors = mixed::parse(&source).expect_err("unclosed nesting must reject");
        assert_eq!(
            (errors[0].start, errors[0].end),
            (source.len(), source.len()),
            "depth {depth}: typed rejection at physical EOF"
        );
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < TIME_BOUND,
        "unclosed nesting campaign took {elapsed:?}"
    );
    eprintln!(
        "w4-receipt nesting-unclosed depths={} max={DOCUMENT_SAFE_DEPTH} elapsed={elapsed:?}",
        depths.len()
    );
}

/// The flat-document builder and its drop path are stack-safe far beyond the
/// typed-extraction abort boundary. This test passes today and is the guard
/// that localizes the defect to typed extraction.
#[test]
fn test_document_builder_and_drop_are_stack_safe() {
    let source = nested(DOCUMENT_SAFE_DEPTH);
    let started = Instant::now();
    let document = mixed::parse_document(&source).expect("deep document facts");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_eq!(document.tree().node_count(), 3 * DOCUMENT_SAFE_DEPTH + 3);
    assert_document_invariants(&document, &source, "mixed:deep-document");
    // Exercise the drop path explicitly: a recursive `Drop` would abort here.
    drop(document);
    let elapsed = started.elapsed();
    assert!(elapsed < TIME_BOUND, "deep document build took {elapsed:?}");

    let unclosed_source = unclosed(DOCUMENT_SAFE_DEPTH);
    let document = mixed::parse_document(&unclosed_source).expect("deep failure facts");
    assert_eq!(document.outcome(), ParseOutcome::Recovered);
    drop(document);

    eprintln!("w4-receipt nesting-document-bounds depth={DOCUMENT_SAFE_DEPTH} elapsed={elapsed:?}");
}

fn refused(errors: Vec<ParseError>) {
    let [error] = errors.as_slice() else {
        panic!("expected exactly one depth refusal, got {errors:?}");
    };
    assert!(
        matches!(
            error.reason,
            ParseErrorReason::RecursionLimit {
                depth: 1025,
                limit: 1024
            }
        ),
        "{error:?}"
    );
    // The first refused inner value starts after 1025 opening parentheses.
    assert_eq!((error.start, error.end), (1025, 1025));
    assert!(error.expected.is_empty());
    assert!(error.to_string().contains("typed extraction depth 1025"));
}

fn check_refusal(depth: usize) {
    let source = nested(depth);
    let doc = mixed::parse_document(&source).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    refused(mixed::parse(&source).unwrap_err());
    refused(doc.ast::<mixed::Expr>().unwrap_err());
    refused(
        doc.ast_from_node::<mixed::Expr>(doc.tree().root().node_id())
            .unwrap_err(),
    );
    assert_eq!(doc.tree().node_count(), 3 * depth + 3);
    assert!(doc.diagnostics().is_empty());

    let source = source.replace('1', "x");
    let doc = lambda::parse_document(&source).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    refused(lambda::parse(&source).unwrap_err());
    refused(doc.ast::<lambda::Expr>().unwrap_err());
    refused(
        doc.ast_from_node::<lambda::Expr>(doc.tree().root().node_id())
            .unwrap_err(),
    );
    assert!(doc.diagnostics().is_empty());
}

#[test]
fn nested_values_above_the_limit_return_one_structured_error() {
    assert_eq!(TYPED_SAFE_DEPTH, 1024);
    for depth in [1025, 2048] {
        check_refusal(depth);
    }
}

fn check_small_stack_success(depth: usize) {
    let source = nested(depth);
    let doc = mixed::parse_document(&source).unwrap();
    for value in [
        mixed::parse(&source).unwrap(),
        doc.ast::<mixed::Expr>().unwrap(),
    ] {
        let mut inner = &value;
        for _ in 0..depth {
            let mixed::Expr::Group(7, (), next, ()) = inner else {
                panic!("expected group");
            };
            inner = next;
        }
        assert!(matches!(inner, mixed::Expr::Number(1)));
        drop(value);
    }
    let source = source.replace('1', "x");
    let doc = lambda::parse_document(&source).unwrap();
    for value in [
        lambda::parse(&source).unwrap(),
        doc.ast::<lambda::Expr>().unwrap(),
    ] {
        let mut inner = &value;
        for _ in 0..depth {
            let lambda::Expr::Paren((), next, ()) = inner else {
                panic!("expected parens");
            };
            inner = next;
        }
        assert!(matches!(inner, lambda::Expr::Var(s) if s == "x"));
        drop(value);
    }
}

#[test]
fn small_stack_builds_and_drops_the_limit_and_recovers_from_refusal() {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            check_small_stack_success(64);
            check_small_stack_success(TYPED_SAFE_DEPTH);
            check_refusal(TYPED_SAFE_DEPTH + 1);
            check_refusal(DOCUMENT_SAFE_DEPTH);
            check_small_stack_success(TYPED_SAFE_DEPTH);
        })
        .unwrap()
        .join()
        .unwrap();
}

/// A long sum is ordinary input, although each operator nests the left side
/// one level deeper. The spawned thread has the default 2 MiB stack.
#[test]
fn an_operator_chain_of_a_thousand_terms_is_a_usable_value() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            for terms in [257, 258, 1000, TYPED_SAFE_DEPTH + 1] {
                let source = vec!["1"; terms].join(" + ");
                let value = arithmetic::parse(&source).unwrap();
                let mut inner = &value;
                for _ in 1..terms {
                    let arithmetic::Expr::Add(left, (), right) = inner else {
                        panic!("expected a sum");
                    };
                    assert!(matches!(right.as_ref(), arithmetic::Expr::Number(1)));
                    inner = left;
                }
                assert!(matches!(inner, arithmetic::Expr::Number(1)));
                // Applications print and compare these values with derives.
                assert_eq!(format!("{value:?}").matches("Add(").count(), terms - 1);
                let document = arithmetic::parse_document(&source).unwrap();
                let projected = document.ast::<arithmetic::Expr>().unwrap();
                assert!(projected == value);
            }
            let source = vec!["1"; TYPED_SAFE_DEPTH + 2].join(" + ");
            let errors = arithmetic::parse(&source).unwrap_err();
            assert!(matches!(
                errors[0].reason,
                ParseErrorReason::RecursionLimit { .. }
            ));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn legacy_shim_panics_with_the_reason_instead_of_overflowing() {
    use adze::Extract;
    let source = nested(TYPED_SAFE_DEPTH + 1);
    let mut parser = adze::pure_parser::Parser::new();
    parser.set_language(mixed::language()).unwrap();
    let result = parser.parse_string(&source);
    assert!(result.errors.is_empty());
    let root = result.root.as_ref().unwrap();
    refused(vec![
        mixed::Expr::try_extract(Some(root), source.as_bytes(), 0, None).unwrap_err(),
    ]);
    let payload =
        std::panic::catch_unwind(|| mixed::Expr::extract(Some(root), source.as_bytes(), 0, None))
            .expect_err("raw extract has no Result channel");
    let text = payload.downcast_ref::<String>().expect("formatted panic");
    assert!(text.contains("typed extraction depth 1025"), "{text}");
    assert!(text.contains("1024"));
}
