//! One original byte sequence per process under fuzz/replay_generated.py.
//! Ordinary Cargo tests run a small smoke sample without an external watchdog.
#![cfg(all(feature = "pure-rust", feature = "glr", feature = "runtime-e2e"))]

#[path = "support/reliability_harness.rs"]
mod harness;

use adze::{
    __private::{EngineDispatch, engine_dispatch_for_language},
    document::{AdzeDocument, ParseOutcome},
    errors::{ParseError, ParseErrorReason},
    glr_streaming_runtime::{TrueGlrParseRoute, last_true_glr_parse_route},
    pure_parser::Parser,
};
use adze_example::{
    arithmetic::grammar as lr, native_failure_facts_1030::grammar as glr,
    typed_ast_contract::grammar as addition,
};
use std::{fmt::Debug, ops::Range};

const MAX_BYTES: usize = 16;

// Both languages require decimal numbers separated by binary operators.
// Independently check syntax and record any i32 overflow. Whitespace can
// separate tokens but cannot splice two numbers into one.
fn admitted(source: &str, operators: &[u8]) -> Option<Vec<Range<usize>>> {
    let bytes = source.as_bytes();
    let space = |b: &u8| b.is_ascii_whitespace() || *b == 0x0b;
    let mut overflow = Vec::new();
    let mut cursor = 0;
    loop {
        while bytes.get(cursor).is_some_and(space) {
            cursor += 1;
        }
        let start = cursor;
        while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor += 1;
        }
        if cursor == start {
            return None;
        }
        if source[start..cursor].parse::<i32>().is_err() {
            overflow.push(start..cursor);
        }
        while bytes.get(cursor).is_some_and(space) {
            cursor += 1;
        }
        if cursor == bytes.len() {
            return Some(overflow);
        }
        if !operators.contains(&bytes[cursor]) {
            return None;
        }
        cursor += 1;
    }
}

fn observe<T: adze::Extract<T> + PartialEq + Debug>(
    source: &str,
    operators: &[u8],
    doc: AdzeDocument,
    parsed: Result<T, Vec<ParseError>>,
) -> (ParseOutcome, String, String) {
    let label = hex::encode(source);
    harness::assert_document_invariants(&doc, source, &label);
    let expected = admitted(source, operators);
    assert_eq!(
        doc.outcome() == ParseOutcome::Complete,
        expected.is_some(),
        "{label}"
    );
    let ast = doc.ast::<T>();
    match (&parsed, &ast) {
        (Ok(value), Ok(extracted)) => {
            assert_eq!(expected, Some(Vec::new()), "{label}");
            assert_eq!(value, extracted, "{label}");
        }
        (Err(direct), Err(extracted)) => {
            assert_eq!(direct[0].byte_span(), extracted[0].byte_span(), "{label}");
            assert_eq!(direct[0].expected, extracted[0].expected, "{label}");
            if let Some(overflows) = expected {
                for errors in [direct, extracted] {
                    assert!(matches!(
                        errors[0].reason,
                        ParseErrorReason::ConversionFailed(_)
                    ));
                    assert!(overflows.contains(&errors[0].byte_span()), "{label}");
                }
            } else {
                assert_eq!(
                    direct[0].byte_span(),
                    doc.diagnostics()[0].byte_span(),
                    "{label}"
                );
            }
        }
        _ => panic!("{label} differs between parse {parsed:?} and document {ast:?}"),
    }
    (
        doc.outcome(),
        harness::document_fingerprint(&doc),
        format!("{parsed:?}"),
    )
}

fn exercise(bytes: &[u8]) {
    assert!(bytes.len() <= MAX_BYTES);
    let id = hex::encode(bytes);
    let Ok(source) = std::str::from_utf8(bytes) else {
        let mut parser = Parser::new();
        parser.set_language(addition::language()).unwrap();
        let result = parser.parse_bytes(bytes);
        assert!(!result.errors.is_empty());
        for error in &result.errors {
            assert!(error.work_limit.is_none() && error.position <= bytes.len());
        }
        eprintln!(
            "\nmutation hex={id} unsupported=str byte_errors={}",
            result.errors.len()
        );
        return;
    };
    let deterministic = || {
        observe(
            source,
            b"-*",
            lr::parse_document(source).unwrap(),
            lr::parse(source),
        )
    };
    let streaming = || {
        let doc = glr::parse_document(source).unwrap();
        assert_eq!(
            last_true_glr_parse_route(),
            Some(TrueGlrParseRoute::StreamingDriver)
        );
        observe(source, b"-+*/", doc, glr::parse(source))
    };
    let before_lr = last_true_glr_parse_route();
    let first = deterministic();
    assert_eq!(
        last_true_glr_parse_route(),
        before_lr,
        "LR set the GLR marker"
    );
    let second = streaming();
    assert_eq!(first, deterministic());
    assert_eq!(second, streaming());
    eprintln!(
        "\nmutation hex={id} lr={:?} streaming={:?}",
        first.0, second.0
    );
}

#[test]
fn test_mutated_bytes_reach_the_admitted_engines() {
    assert_eq!(
        engine_dispatch_for_language(lr::language()),
        EngineDispatch::DeterministicLr
    );
    assert_eq!(
        engine_dispatch_for_language(glr::language()),
        EngineDispatch::StreamingGlr
    );
    assert_eq!(last_true_glr_parse_route(), None);
    if let Some(hex) = std::env::var_os("ADZE_1071_CASE") {
        exercise(&hex::decode(hex.to_str().unwrap()).unwrap());
    } else {
        for sample in ["1-2*3", "1+2\u{0}", "", "1 * λ", "2147483648", "1/2"] {
            exercise(sample.as_bytes());
        }
        exercise(b"1+\xff");
    }
}
