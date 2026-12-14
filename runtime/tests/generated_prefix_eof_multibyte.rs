//! Boundary controls for #1174: a lexical failure that follows a valid source
//! prefix must be reported, while a legitimate prefix end at physical EOF must
//! stay clean.
//!
//! The primary generated-prefix suite (`generated_prefix_eof.rs`) already pins
//! ASCII and two-byte suffix rejection on the deterministic route. This file
//! covers the remaining boundary classes:
//!
//! * a four-byte UTF-8 scalar and a three-byte BMP scalar suffix,
//! * a raw non-UTF-8 `parse_bytes` suffix (including a truncated sequence),
//! * a suffix after a *multi-token* valid prefix,
//! * the same unknown NUL/astral suffixes on the real streaming GLR route,
//! * controls that trailing grammar extras and true EOF are not errors.

#![cfg(feature = "pure-rust")]

use adze::document::ParseOutcome;
use adze_example::typed_ast_contract::grammar as deterministic;

/// Four-byte scalar: an astral-plane emoji.
const ASTRAL: &str = "\u{1F600}";
/// Three-byte scalar: a BMP CJK ideograph.
const BMP: &str = "\u{5C3E}";

fn assert_recovered_prefix_failure(source: &str, expected: std::ops::Range<usize>, found: &str) {
    let errors = deterministic::parse(source).expect_err("unknown suffix cannot accept a prefix");
    assert_eq!(errors[0].byte_span(), expected, "{source:?}");
    assert_eq!(errors.len(), 1, "one invalid scalar: {source:?}");
    let document = deterministic::parse_document(source).expect("retain invalid-input document");
    assert_ne!(document.outcome(), ParseOutcome::Complete, "{source:?}");
    assert_eq!(document.diagnostics().len(), 1, "{source:?}");
    let diagnostic = &document.diagnostics()[0];
    assert_eq!(diagnostic.byte_span(), expected, "{source:?}");
    assert_eq!(diagnostic.found.as_deref(), Some(found), "{source:?}");
    assert_eq!(diagnostic.expected, errors[0].expected, "{source:?}");
    assert!(document.tree().has_errors(), "{source:?}");
    assert!(document.ast::<deterministic::Expr>().is_err(), "{source:?}");
}

#[test]
fn test_deterministic_multibyte_scalar_suffixes_keep_exact_scalar_spans() {
    for (source, span, found) in [
        (format!("17{ASTRAL}"), 2..6, ASTRAL),
        (format!("17{BMP}"), 2..5, BMP),
    ] {
        assert_recovered_prefix_failure(&source, span, found);
    }
    // The valid prefix itself still lexes as the exact numeric leaf; only the
    // appended scalar is diagnosed.
    let parsed = {
        let mut parser = adze::pure_parser::Parser::new();
        parser.set_language(deterministic::language()).unwrap();
        parser.parse_string(&format!("17{ASTRAL}"))
    };
    let root = parsed.root.expect("retain recovery syntax");
    let numbers: Vec<_> = {
        let mut pending = vec![&root];
        let mut numbers = Vec::new();
        while let Some(node) = pending.pop() {
            if node.kind() == r"/\d+/" {
                numbers.push(node.start_byte()..node.end_byte());
            }
            pending.extend(node.children());
        }
        numbers
    };
    assert_eq!(numbers, vec![0..2], "the valid prefix stays a 17 leaf");
}

#[test]
fn test_deterministic_physical_eof_and_trailing_extras_stay_complete() {
    // Controls: a valid prefix followed by declared whitespace extras, or by
    // physical EOF, is a clean parse and must never become a lexical failure.
    for source in ["17", "17 ", "17\n", "17\r", "17\r\n", "\n17\n", " 17\t"] {
        let mut parser = adze::pure_parser::Parser::new();
        parser.set_language(deterministic::language()).unwrap();
        let parsed = parser.parse_string(source);
        assert!(parsed.errors.is_empty(), "{source:?}: {:?}", parsed.errors);
        let root = parsed.root.expect("clean root");
        assert!(!root.has_error(), "{source:?}");
        assert_eq!(
            root.start_byte()..root.end_byte(),
            0..source.len(),
            "{source:?}"
        );
        let document = deterministic::parse_document(source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert!(document.diagnostics().is_empty(), "{source:?}");
        assert_eq!(
            deterministic::parse(source).unwrap(),
            deterministic::Expr::Number(17),
            "{source:?}"
        );
    }
}

#[test]
fn test_deterministic_multi_token_prefix_is_never_accepted() {
    use adze_example::repetitions::grammar2;
    // A valid two-number prefix must not be accepted when the suffix is
    // unlexable; the exact offending span is still reported.
    for (source, span, found) in [
        ("1 2x".to_string(), 3..4, "x"),
        ("1 2\0".to_string(), 3..4, "\0"),
        (format!("1 2{ASTRAL}"), 3..7, ASTRAL),
    ] {
        assert!(grammar2::parse(&source).is_err(), "{source:?}");
        let document = grammar2::parse_document(&source).expect("invalid-input document");
        assert_ne!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert_eq!(document.diagnostics().len(), 1, "{source:?}");
        assert_eq!(document.diagnostics()[0].byte_span(), span, "{source:?}");
        assert_eq!(document.diagnostics()[0].found.as_deref(), Some(found));
        assert!(
            document.ast::<grammar2::NumberList>().is_err(),
            "{source:?}"
        );
    }
    // Control: the same prefix without the suffix is exact.
    let value = grammar2::parse("1 2").expect("valid repetition");
    let spans: Vec<_> = value
        .numbers
        .value
        .iter()
        .map(|item| (item.value, item.span))
        .collect();
    assert_eq!(spans, vec![(1, (0, 1)), (2, (2, 3))]);
    assert_eq!(
        grammar2::parse_document("1 2").unwrap().outcome(),
        ParseOutcome::Complete
    );
}

#[test]
fn test_deterministic_raw_invalid_utf8_suffix_has_bounded_facts() {
    // `parse_bytes` accepts arbitrary bytes, so the suffix need not be UTF-8.
    // Complete-scalar failures consume exactly one scalar; a truncated
    // sequence reports each raw invalid byte, never a prefix acceptance.
    for (source, positions) in [
        (&b"17\xff"[..], vec![2]),
        (&b"17\x80"[..], vec![2]),
        // Valid three- and four-byte scalars stay one invalid token each.
        (&b"17\xe2\x98\x83"[..], vec![2]),
        (&b"17\xf0\x9f\x98\x80"[..], vec![2]),
        // Truncated three-byte sequence: two raw invalid bytes.
        (&b"17\xe2\x98"[..], vec![2, 3]),
    ] {
        let mut parser = adze::pure_parser::Parser::new();
        parser.set_language(deterministic::language()).unwrap();
        let parsed = parser.parse_bytes(source);
        let actual: Vec<_> = parsed.errors.iter().map(|error| error.position).collect();
        assert_eq!(actual, positions, "{source:?}");
        let root = parsed.root.expect("retain recovery syntax");
        assert!(root.has_error(), "{source:?}");
        assert!(root.start_byte() <= root.end_byte());
        assert!(root.end_byte() <= source.len(), "{source:?}");
    }
}

#[cfg(feature = "glr")]
#[test]
fn test_streaming_unknown_scalars_reject_without_conversion() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    use adze_example::native_failure_facts_1030::{
        NATIVE_FAILURE_FACTS_1030_CALLS as calls, grammar as conflicted,
    };
    use std::sync::atomic::Ordering;
    assert_eq!(
        engine_dispatch_for_language(conflicted::language()),
        EngineDispatch::StreamingGlr
    );
    for (source, span, found) in [
        ("17\0".to_string(), 2..3, "\0"),
        (format!("17{ASTRAL}"), 2..6, ASTRAL),
        ("17 \0".to_string(), 3..4, "\0"),
        // The NUL is interior: the driver must still fail at it rather than
        // accept the `17` prefix or continue past the invalid byte.
        ("17\0+2".to_string(), 2..3, "\0"),
    ] {
        calls.store(0, Ordering::SeqCst);
        let errors = conflicted::parse(&source).expect_err("streaming route must reject suffix");
        assert_eq!(errors[0].byte_span(), span, "{source:?}");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "syntax failure cannot invoke conversion: {source:?}"
        );
        let document = conflicted::parse_document(&source).expect("native failure document");
        assert_ne!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert_eq!(document.diagnostics().len(), 1, "{source:?}");
        assert_eq!(document.diagnostics()[0].byte_span(), span, "{source:?}");
        assert_eq!(
            document.diagnostics()[0].found.as_deref(),
            Some(found),
            "{source:?}"
        );
        assert_eq!(document.diagnostics()[0].expected, errors[0].expected);
        assert!(document.ast::<conflicted::Expr>().is_err(), "{source:?}");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "no observer reparse or converter: {source:?}"
        );
    }
    // Controls on the same route: true EOF (with declared whitespace extras)
    // is still complete and still converts exactly once.
    for source in ["17", "17 "] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            conflicted::parse(source).unwrap(),
            conflicted::Expr::Number(17)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1, "{source:?}");
        let document = conflicted::parse_document(source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert!(document.diagnostics().is_empty(), "{source:?}");
    }
}
