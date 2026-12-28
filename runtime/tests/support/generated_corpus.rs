//! Replay the physical #1071 inputs through the two generated engines.
//! This is the only streaming test in this binary. Its process-wide witness
//! starts empty and is checked before any direct driver or typed GLR call.

#[path = "reliability_harness.rs"]
mod harness;

use super::original_corpus;
use adze::{
    __private::{EngineDispatch, engine_dispatch_for_language},
    document::{AdzeDocument, ParseOutcome},
    errors::ParseError,
    glr_streaming_runtime::{TrueGlrParseRoute, last_true_glr_parse_route},
    pure_parser::Parser,
};
use adze_example::{
    arithmetic::grammar as lr, native_failure_facts_1030::grammar as glr,
    typed_ast_contract::grammar as addition,
};
use std::ops::Range;

enum Expected<T> {
    Clean(T),
    Rejected(ParseOutcome, Range<usize>),
}

fn expected(source: &str) -> (Expected<lr::Expression>, Expected<glr::Expr>) {
    use Expected::{Clean, Rejected};
    use ParseOutcome::{Failed, Recovered};
    use glr::Expr::{Binary, Number as Digit};
    use lr::Expression::{Mul, Number, Sub};

    // Arithmetic resolves precedence and left associativity. The streaming
    // grammar has no precedence and selects the right-nested alternative.
    let product = || Box::new(Binary(Box::new(Digit(2)), "*".into(), Box::new(Digit(3))));
    match source {
        "1-2*3" => (
            Clean(Sub(
                Box::new(Number(1)),
                (),
                Box::new(Mul(Box::new(Number(2)), (), Box::new(Number(3)))),
            )),
            Clean(Binary(Box::new(Digit(1)), "-".into(), product())),
        ),
        "1*2*3" => (
            Clean(Mul(
                Box::new(Mul(Box::new(Number(1)), (), Box::new(Number(2)))),
                (),
                Box::new(Number(3)),
            )),
            Clean(Binary(Box::new(Digit(1)), "*".into(), product())),
        ),
        "" | "  \t\n " => {
            let eof = source.len()..source.len();
            (Rejected(Failed, eof.clone()), Rejected(Failed, eof))
        }
        // Only the streaming grammar admits '+'. It must reach the NUL,
        // second operator or missing operand rather than reject the first '+'.
        "1+2\0" => (Rejected(Recovered, 1..2), Rejected(Recovered, 3..4)),
        "1+2\0\0" => (Rejected(Recovered, 1..2), Rejected(Recovered, 3..5)),
        "1++" => (Rejected(Recovered, 1..3), Rejected(Recovered, 2..3)),
        "1+" => (Rejected(Recovered, 1..2), Rejected(Recovered, 2..2)),
        "é+1" => (Rejected(Recovered, 0..3), Rejected(Recovered, 0..2)),
        "foo+bar" => (Rejected(Failed, 0..7), Rejected(Recovered, 0..3)),
        "((1+2)*3)" => (Rejected(Recovered, 0..2), Rejected(Recovered, 0..2)),
        _ => panic!("missing generated oracle for {source:?}"),
    }
}

fn check<T: adze::Extract<T> + std::fmt::Debug + PartialEq>(
    id: &str,
    source: &str,
    route: EngineDispatch,
    doc: AdzeDocument,
    parsed: Result<T, Vec<ParseError>>,
    oracle: Expected<T>,
) {
    let stats = harness::assert_document_invariants(&doc, source, id);
    assert_eq!(doc.tree().root().byte_range(), 0..source.len(), "{id}");
    match oracle {
        Expected::Clean(value) => {
            assert_eq!(doc.outcome(), ParseOutcome::Complete, "{id}");
            assert_eq!(parsed.unwrap(), value, "{id}: parse");
            assert_eq!(doc.ast::<T>().unwrap(), value, "{id}: document AST");
        }
        Expected::Rejected(outcome, span) => {
            assert_eq!(doc.outcome(), outcome, "{id}");
            assert_eq!(doc.diagnostics()[0].byte_span(), span, "{id}");
            let found = if span.is_empty() {
                "end of input"
            } else {
                &source[span.clone()]
            };
            assert_eq!(doc.diagnostics()[0].found.as_deref(), Some(found), "{id}");
            for errors in [parsed.unwrap_err(), doc.ast::<T>().unwrap_err()] {
                assert_eq!(errors[0].byte_span(), span, "{id}: first error");
                assert_eq!(errors[0].expected, doc.diagnostics()[0].expected, "{id}");
            }
        }
    }
    eprintln!(
        "generated-replay seed={id} route={route:?} outcome={:?} first={:?} nodes={} edges={}",
        doc.outcome(),
        doc.diagnostics().first().map(|error| error.byte_span()),
        stats.nodes,
        stats.edges,
    );
}

#[test]
fn invalid_fixture_fails_before_accepting_bytes() {
    let mut broken = *addition::language();
    broken.version = 0;
    let mut parser = Parser::new();
    let error = parser
        .set_language(Box::leak(Box::new(broken)))
        .unwrap_err();
    assert!(error.contains("Incompatible language version"));
    assert!(parser.language().is_none());
}

#[test]
#[should_panic(expected = "corrupt-value: parse")]
fn oracle_rejects_wrong_value_even_when_both_projections_agree() {
    check(
        "corrupt-value",
        "42",
        engine_dispatch_for_language(lr::language()),
        lr::parse_document("42").unwrap(),
        lr::parse("42"),
        Expected::Clean(lr::Expression::Number(43)),
    );
}

#[test]
fn original_bytes_reach_generated_engines_and_documents() {
    let seeds = original_corpus();
    let lr_route = engine_dispatch_for_language(lr::language());
    let glr_route = engine_dispatch_for_language(glr::language());
    assert_eq!(lr_route, EngineDispatch::DeterministicLr);
    assert_eq!(glr_route, EngineDispatch::StreamingGlr);
    let mut byte_parser = Parser::new();
    byte_parser.set_language(addition::language()).unwrap();
    let (mut lr_count, mut glr_count, mut unsupported) = (0, 0, 0);
    for seed in &seeds {
        let Some(source) = seed.text() else {
            // No lossy conversion and no success credit on either &str route.
            let rejected = byte_parser.parse_bytes(&seed.bytes);
            assert!(rejected.root.is_some_and(|root| root.has_error()));
            assert_eq!(rejected.errors[0].position, 2, "first invalid byte");
            eprintln!(
                "generated-replay seed={} unsupported=str byte_route=addition errors={}",
                seed.id(),
                rejected.errors.len()
            );
            unsupported += 1;
            continue;
        };
        let (lr_oracle, glr_oracle) = expected(source);
        let id = seed.id();
        check(
            &id,
            source,
            lr_route,
            lr::parse_document(source).unwrap(),
            lr::parse(source),
            lr_oracle,
        );
        lr_count += 1;
        if glr_count == 0 {
            assert_eq!(last_true_glr_parse_route(), None, "fresh process after LR");
        }
        let document = glr::parse_document(source).unwrap();
        assert_eq!(
            last_true_glr_parse_route(),
            Some(TrueGlrParseRoute::StreamingDriver)
        );
        check(
            &id,
            source,
            glr_route,
            document,
            glr::parse(source),
            glr_oracle,
        );
        glr_count += 1;
    }
    assert_eq!((lr_count, glr_count, unsupported), (11, 11, 1));
    eprintln!(
        "generated-replay lr={lr_count} streaming={glr_count} unsupported={unsupported} recorded={:?}",
        last_true_glr_parse_route()
    );
}
