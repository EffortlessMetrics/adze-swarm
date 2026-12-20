//! Native GLR failure facts (#1030): a streaming-routed conflicted grammar
//! with a counted fallible (`try_transform`) leaf must surface the native
//! selected-tree conversion error exactly once.
//!
//! The fixture grammar (`adze_example::native_failure_facts_1030`) mirrors
//! `ambiguous_expr` so it keeps genuine shift/reduce conflicts and routes
//! through the stack-aware streaming driver; its only difference is a
//! counted `try_transform` number leaf. The single test below proves, in
//! clean -> failure -> clean order:
//!
//! 1. `parse()` and document-AST projection each invoke extraction exactly
//!    once with an identical `ConversionFailed` message and byte span.
//! 2. The route observation proves the streaming driver executed.
//! 3. A clean parse after the failure still succeeds with a single
//!    conversion call (counter/reset hygiene).

#![cfg(all(feature = "pure-rust", feature = "glr", feature = "runtime-e2e"))]

use std::sync::atomic::Ordering;

use adze::errors::ParseErrorReason;
use adze::glr_streaming_runtime::{TrueGlrParseRoute, last_true_glr_parse_route};
use adze_example::native_failure_facts_1030::NATIVE_FAILURE_FACTS_1030_CALLS;
use adze_example::native_failure_facts_1030::grammar;
use adze_example::native_failure_facts_1030::grammar::Expr;

const OVERFLOW_SOURCE: &str = "2147483648";

/// The counter is process-global, so every test that reads exact counts
/// serializes on this lock instead of depending on the harness thread count.
static CALLS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock_calls() -> std::sync::MutexGuard<'static, ()> {
    CALLS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn reset_calls() {
    NATIVE_FAILURE_FACTS_1030_CALLS.store(0, Ordering::SeqCst);
}

fn calls() -> usize {
    NATIVE_FAILURE_FACTS_1030_CALLS.load(Ordering::SeqCst)
}

#[test]
fn native_failure_facts_1030_fixture_routes_through_streaming_driver() {
    let language = grammar::language();
    let table = adze::decoder::decode_parse_table(language);
    assert!(
        adze::glr_streaming_runtime::should_route_conflict_table_through_streaming_driver(
            language, &table
        ),
        "native_failure_facts_1030 must stay a streaming-routed conflicted grammar"
    );
}

#[test]
fn native_failure_facts_1030_single_extraction_with_identical_facts() {
    let _guard = lock_calls();
    // Clean parse first: one number leaf, exactly one conversion call.
    reset_calls();
    let clean = grammar::parse("42").expect("clean input must parse");
    assert_eq!(clean, Expr::Number(42));
    assert_eq!(
        calls(),
        1,
        "clean parse() must invoke the fallible leaf exactly once"
    );

    // Failure through parse(): extraction must run exactly once, so the
    // native selected-tree ConversionFailed error surfaces unchanged.
    reset_calls();
    let parse_errors =
        grammar::parse(OVERFLOW_SOURCE).expect_err("overflowing digit run must fail conversion");
    assert_eq!(
        calls(),
        1,
        "failing parse() must invoke extraction exactly once (no LR-substitution reparse)"
    );
    assert_eq!(
        last_true_glr_parse_route(),
        Some(TrueGlrParseRoute::StreamingDriver),
        "failing parse() must execute the streaming driver"
    );
    let from_parse = parse_errors
        .first()
        .expect("conversion failure must yield at least one structured error");
    let ParseErrorReason::ConversionFailed(parse_message) = &from_parse.reason else {
        panic!("overflow must be a ConversionFailed error, got: {from_parse:?}");
    };
    assert_eq!(from_parse.byte_span(), 0..OVERFLOW_SOURCE.len());

    // Failure through the document pipeline: parse_document() retains syntax
    // without running typed extraction, then ast() converts exactly once.
    reset_calls();
    let document = grammar::parse_document(OVERFLOW_SOURCE)
        .expect("document parse must retain syntax when AST conversion fails");
    assert_eq!(
        calls(),
        0,
        "parse_document() must not run typed extraction while building the document"
    );
    let document_errors = document
        .ast::<Expr>()
        .expect_err("document AST projection must report the conversion failure");
    assert_eq!(
        calls(),
        1,
        "document ast() must invoke extraction exactly once"
    );
    let from_document = document_errors
        .first()
        .expect("document conversion failure must yield at least one structured error");
    assert_eq!(from_parse.byte_span(), from_document.byte_span());
    assert_eq!(from_parse.to_string(), from_document.to_string());
    assert!(
        from_document.to_string().contains(parse_message.as_str()),
        "document AST must preserve the parse() conversion text: {from_document}"
    );

    // Clean parse after the failure: counter/reset hygiene, no stuck state.
    reset_calls();
    let clean_again = grammar::parse("42").expect("clean input must parse after a failure");
    assert_eq!(clean_again, Expr::Number(42));
    assert_eq!(
        calls(),
        1,
        "post-failure clean parse() must invoke the fallible leaf exactly once"
    );
}

/// #1030 rejection-path falsifier: when the selected engine rejects the
/// syntax, the native failure is the only reported authority.
///
/// A cross-engine typed-LR reparse (the removed `lr_diagnostics` observer)
/// would run the counted `try_transform` leaf while collecting the other
/// engine's diagnostics, so a zero count after a failing `parse()` is direct
/// evidence that no second engine's typed extraction ran. The same failure
/// must not be reinterpreted as a successful prefix, and neither surface may
/// extract a typed AST from recovered syntax.
#[test]
fn native_failure_facts_1030_syntax_failure_keeps_native_authority() {
    use adze::document::ParseOutcome;

    let _guard = lock_calls();

    // Clean control first: `Complete`, no diagnostics, one conversion.
    reset_calls();
    assert_eq!(
        grammar::parse("42").expect("clean control"),
        Expr::Number(42)
    );
    assert_eq!(calls(), 1);
    reset_calls();
    let clean = grammar::parse_document("42").expect("clean document");
    assert_eq!(clean.outcome(), ParseOutcome::Complete);
    assert!(clean.diagnostics().is_empty());
    assert_eq!(calls(), 0, "clean document build runs no conversion");

    struct Case {
        label: &'static str,
        source: &'static str,
        span: std::ops::Range<usize>,
        expected: &'static [&'static str],
        unexpected_eof: bool,
        found: &'static str,
        outcome: ParseOutcome,
    }

    let cases = [
        Case {
            label: "trailing operator at EOF",
            source: "42 +",
            span: 4..4,
            expected: &["number"],
            unexpected_eof: true,
            found: "end of input",
            outcome: ParseOutcome::Recovered,
        },
        Case {
            label: "valid prefix plus trailing number",
            source: "42 43",
            span: 3..4,
            expected: &["/[-+*/]/", "end"],
            unexpected_eof: false,
            found: "4",
            outcome: ParseOutcome::Failed,
        },
        Case {
            label: "invalid token after operator",
            source: "42 + @",
            span: 5..6,
            expected: &["number"],
            unexpected_eof: false,
            found: "@",
            outcome: ParseOutcome::Failed,
        },
    ];

    for case in cases {
        let expected: Vec<String> = case
            .expected
            .iter()
            .map(|name| (*name).to_string())
            .collect();

        // Typed parse: one native error, zero semantic extraction.
        reset_calls();
        let errors = grammar::parse(case.source).expect_err(case.label);
        assert_eq!(
            calls(),
            0,
            "{}: diagnostics must not run typed extraction (no cross-engine reparse)",
            case.label
        );
        assert_eq!(
            last_true_glr_parse_route(),
            Some(TrueGlrParseRoute::StreamingDriver),
            "{}: the failure must come from the streaming driver",
            case.label
        );
        assert_eq!(errors.len(), 1, "{}: one native failure", case.label);
        assert_eq!(errors[0].byte_span(), case.span, "{}", case.label);
        assert_eq!(errors[0].expected, expected, "{}", case.label);
        assert_eq!(
            matches!(errors[0].reason, ParseErrorReason::UnexpectedEof),
            case.unexpected_eof,
            "{}: error class {:?}",
            case.label,
            errors[0].reason
        );

        // Document: same facts, full source span (no accepted prefix),
        // still no extraction while the document is being built.
        reset_calls();
        let document = grammar::parse_document(case.source).expect("bad syntax yields a document");
        assert_eq!(
            calls(),
            0,
            "{}: document build must not run typed extraction",
            case.label
        );
        assert_eq!(document.outcome(), case.outcome, "{}", case.label);
        assert_eq!(document.diagnostics().len(), 1, "{}", case.label);
        let diagnostic = &document.diagnostics()[0];
        assert_eq!(diagnostic.byte_span(), case.span, "{}", case.label);
        assert_eq!(
            diagnostic.expected, expected,
            "{}: document expected facts",
            case.label
        );
        assert_eq!(
            diagnostic.found.as_deref(),
            Some(case.found),
            "{}: document found fact",
            case.label
        );
        assert_eq!(
            document.tree().root().byte_range(),
            0..case.source.len(),
            "{}: the document root covers the whole source, not a prefix",
            case.label
        );

        // Extraction is refused from recovered/failed syntax without running
        // the converter.
        let ast_errors = document
            .ast::<Expr>()
            .expect_err("recovered syntax must not extract a typed AST");
        let [original] = errors.as_slice() else {
            panic!("expected one typed error for {}", case.label)
        };
        let [projected] = ast_errors.as_slice() else {
            panic!("expected one projected error for {}", case.label)
        };
        assert_eq!(
            projected.reason.to_string(),
            original.reason.to_string(),
            "{}",
            case.label
        );
        assert_eq!(
            projected.to_string(),
            original.to_string(),
            "{}",
            case.label
        );
        if case.unexpected_eof {
            // Recovery stores the terse message. Display includes the structured expectation.
            assert_eq!(diagnostic.message, "unexpected end of input");
            assert!(matches!(projected.reason, ParseErrorReason::UnexpectedEof));
            assert_eq!(
                diagnostic.to_string(),
                "unexpected end of input, expected one of: number at 1:5 (bytes 4..4)"
            );
        }
        assert_eq!(
            calls(),
            0,
            "{}: refusing extraction must not run the converter",
            case.label
        );
    }

    // Clean input after the failures still parses exactly.
    reset_calls();
    assert_eq!(
        grammar::parse("42").expect("clean parse after failures"),
        Expr::Number(42)
    );
    assert_eq!(calls(), 1);
}
