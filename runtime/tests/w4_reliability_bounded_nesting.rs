//! W4 bounded runtime reliability campaign — bounded nesting (#1071 → #879).
//!
//! Two independent obligations are separated here:
//!
//! 1. **Bounded execution evidence (green).** Within a recorded structural
//!    bound, valid deep nesting parses cleanly with an exact node-count oracle,
//!    unclosed deep nesting returns a clean structured error, and dropping the
//!    flat document is stack-safe far beyond the typed bound. An intentionally
//!    ambiguous conflicted chain is refused at the engine's explicit stack cap
//!    (that receipt lives in `w4_reliability_streaming_glr.rs`).
//!
//! 2. **A genuine, minimized defect (red, currently unpatched).** The *typed*
//!    extraction path (`grammar::parse()` and `Document::ast::<T>()`) recurses
//!    one frame per nesting level with no explicit depth cap and overflows the
//!    thread stack at depth 512 (1025-byte input) under the lane's recorded
//!    `RUST_TEST_THREADS=2` test configuration. A stack overflow aborts the
//!    process (`0xC00000FD`), so it cannot be caught, converted to
//!    `Result::Err`, or recovered by the caller. `parse_document()` without
//!    typed extraction survives depth 4096, so the defect is in typed
//!    extraction, not the flat tree builder.
//!
//! The defect regression is `#[ignore]`d so ordinary CI stays green while the
//! failure remains reproducible on demand:
//!
//! ```text
//! cargo test -p adze --features "pure-rust,glr,runtime-e2e" \
//!   --test w4_reliability_bounded_nesting \
//!   w4_defect_typed_extraction_stack_overflow_at_depth_512 \
//!   -- --exact --ignored --nocapture
//! ```
//!
//! Observed raw failure text (Windows, rustc 1.95.0, debug test build):
//!
//! ```text
//! thread 'w4_defect_typed_extraction_stack_overflow_at_depth_512' (NNNNN) has overflowed its stack
//! error: test failed, to rerun pass `-p adze --test w4_reliability_bounded_nesting`
//!   process didn't exit successfully: `...w4_reliability_bounded_nesting-<hash>.exe
//!   w4_defect_typed_extraction_stack_overflow_at_depth_512 --exact --ignored --nocapture`
//!   (exit code: 0xc00000fd, STATUS_STACK_OVERFLOW)
//! ```
//!
//! Minimized reproducer (smallest bounded stack): a 129-byte input
//! `"("*64 + "1" + ")"*64` on a 256 KiB thread aborts; the default-config
//! reproducer is depth 512. The observed boundary at depth is: 384 passes,
//! 448 aborts (single-thread default stack), 512 aborts with
//! `RUST_TEST_THREADS=2`. This is reported, not patched: `runtime/src` belongs
//! to other lanes. Fix direction (for the owning lane): an explicit depth
//! budget in typed extraction that returns a structured
//! `ParseErrorReason::ParserWorkLimit`-style refusal, or an iterative extractor.

#![cfg(all(feature = "pure-rust", feature = "glr", feature = "runtime-e2e"))]

#[path = "support/w4_reliability_harness.rs"]
mod harness;

use adze::document::ParseOutcome;
use harness::{W4_TIME_BOUND, assert_document_invariants};
use std::time::Instant;

/// Largest typed-extraction nesting depth proven clean on this host under the
/// lane's recorded test configuration, with margin below the observed abort
/// boundary (384 passes / 448 aborts on a single 1 MiB thread; 512 aborts with
/// `RUST_TEST_THREADS=2`). Depth 384 is additionally observed to pass here; the
/// green suite asserts the safer 256.
const TYPED_SAFE_DEPTH: usize = 256;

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
fn test_w4_valid_nesting_within_bound_is_clean_and_exact() {
    use adze_example::typed_ast_contract::mixed;

    let started = Instant::now();
    let depths = [1usize, 2, 4, 8, 16, 32, 64, 128, 256, TYPED_SAFE_DEPTH];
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
        elapsed < W4_TIME_BOUND,
        "valid nesting campaign took {elapsed:?}"
    );
    eprintln!(
        "w4-receipt nesting-valid depths={} max_typed={TYPED_SAFE_DEPTH} elapsed={elapsed:?}",
        depths.len()
    );
}

#[test]
fn test_w4_unclosed_nesting_returns_clean_structured_error() {
    use adze_example::typed_ast_contract::mixed;

    let started = Instant::now();
    let depths = [1usize, 2, 8, 64, 512, DOCUMENT_SAFE_DEPTH];
    for depth in depths {
        let source = unclosed(depth);
        let document = mixed::parse_document(&source)
            .unwrap_or_else(|error| panic!("depth {depth}: document facts: {error:?}"));
        assert_eq!(
            document.outcome(),
            ParseOutcome::Failed,
            "depth {depth}: unclosed nesting is Failed"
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
        elapsed < W4_TIME_BOUND,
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
fn test_w4_document_builder_and_drop_are_stack_safe() {
    use adze_example::typed_ast_contract::mixed;

    let source = nested(DOCUMENT_SAFE_DEPTH);
    let started = Instant::now();
    let document = mixed::parse_document(&source).expect("deep document facts");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_eq!(document.tree().node_count(), 3 * DOCUMENT_SAFE_DEPTH + 3);
    assert_document_invariants(&document, &source, "mixed:deep-document");
    // Exercise the drop path explicitly: a recursive `Drop` would abort here.
    drop(document);
    let elapsed = started.elapsed();
    assert!(
        elapsed < W4_TIME_BOUND,
        "deep document build took {elapsed:?}"
    );

    let unclosed_source = unclosed(DOCUMENT_SAFE_DEPTH);
    let document = mixed::parse_document(&unclosed_source).expect("deep failure facts");
    assert_eq!(document.outcome(), ParseOutcome::Failed);
    drop(document);

    eprintln!("w4-receipt nesting-document-bounds depth={DOCUMENT_SAFE_DEPTH} elapsed={elapsed:?}");
}

/// DEFECT (unpatched, owner: typed extraction / no-panic boundary #867 family).
///
/// `mixed::parse()` on a *valid* 1025-byte nested document aborts the process
/// with `STATUS_STACK_OVERFLOW` instead of returning a value or a structured
/// error. Reproduce with:
///
/// ```text
/// cargo test -p adze --features "pure-rust,glr,runtime-e2e" \
///   --test w4_reliability_bounded_nesting \
///   w4_defect_typed_extraction_stack_overflow_at_depth_512 \
///   -- --exact --ignored --nocapture
/// ```
///
/// The same input is accepted by `parse_document()` (green test above), so the
/// unbalanced/non-extraction paths stay bounded. `RUST_MIN_STACK` or a larger
/// thread stack moves the boundary but does not cap it: on a 256 KiB thread the
/// 129-byte input at depth 64 already aborts.
#[test]
#[ignore = "genuine unpatched defect: typed extraction stack overflow at depth 512 (see module docs)"]
fn w4_defect_typed_extraction_stack_overflow_at_depth_512() {
    use adze_example::typed_ast_contract::mixed;

    let depth = 512;
    let source = nested(depth);
    assert_eq!(source.len(), 2 * depth + 1);
    // This call aborts the process on the recorded host configuration.
    let parsed = mixed::parse(&source).expect("the document route accepts this input");
    assert_eq!(
        format!("{parsed:?}").matches("Group").count(),
        depth,
        "every nesting level extracts one Group"
    );
}
