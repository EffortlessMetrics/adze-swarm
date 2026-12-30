//! Actual engine entries for generated APIs. The observer exists only
//! under runtime-e2e and captures this invocation on this thread.
#![cfg(all(feature = "pure-rust", feature = "runtime-e2e"))]

use adze::__private::engine_observation::{Event, observe};
use adze::__private::{EngineDispatch, parse_document_with_identity, parse_with_identity};
use adze::Extract;
use adze::document::ParseOutcome;
use adze::errors::ParseErrorReason;
use adze::generated_identity::NativeIdentityError;
use adze::pure_parser::ParsedNode;
use adze_example::{
    dangling_else::grammar as conditional, native_failure_facts_1030::grammar as counted,
    reduce_reduce::grammar as rr, repetitions::grammar as list,
    typed_ast_contract::grammar as arithmetic,
};
use adze_glr_core::conflict_inspection::count_conflicts;

const LR: [Event; 2] = [
    Event::Selected(EngineDispatch::DeterministicLr),
    Event::LrInput,
];
const CONFLICTED: [Event; 2] = if cfg!(feature = "glr") {
    [
        Event::Selected(EngineDispatch::StreamingGlr),
        Event::StreamingInput,
    ]
} else {
    LR
};

fn exactly<R>(expected: &[Event], run: impl FnOnce() -> R) -> R {
    let (result, events) = observe(run);
    assert_eq!(events, expected);
    result
}

#[test]
fn test_resolved_arithmetic_and_list_are_lr() {
    use arithmetic::Expr::{Add, Number};
    for table in [
        arithmetic::START_IDENTITY
            .decode_for(arithmetic::language())
            .unwrap(),
        list::START_IDENTITY.decode_for(list::language()).unwrap(),
    ] {
        let summary = count_conflicts(&table);
        assert_eq!((summary.shift_reduce, summary.reduce_reduce), (0, 0));
    }
    let input = "1+2+3";
    let expected = Add(
        Add(Number(1).into(), (), Number(2).into()).into(),
        (),
        Number(3).into(),
    );
    assert_eq!(exactly(&LR, || arithmetic::parse(input)).unwrap(), expected);
    let doc = exactly(&LR, || arithmetic::parse_document(input)).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert_eq!(doc.tree().root().kind_name(), Some("source_file"));
    assert_eq!(
        exactly(&[], || doc.ast::<arithmetic::Expr>()).unwrap(),
        expected
    );
    let input = "4, 17, 2";
    let direct = exactly(&LR, || list::parse(input)).unwrap();
    let doc = exactly(&LR, || list::parse_document(input)).unwrap();
    let retained = exactly(&[], || doc.ast::<list::NumberList>()).unwrap();
    for parsed in [direct, retained] {
        let numbers: Vec<_> = parsed.numbers.value.iter().map(|n| n.value).collect();
        assert_eq!(numbers, [4, 17, 2]);
    }
}

#[test]
fn test_nested_shift_reduce_and_reduce_reduce_entry_points() {
    use conditional::Expr::Var;
    use conditional::Statement::{IfThen, IfThenElse, Other};
    let sr = conditional::START_IDENTITY
        .decode_for(conditional::language())
        .unwrap();
    assert!(count_conflicts(&sr).shift_reduce > 0);
    let rr = rr::START_IDENTITY.decode_for(rr::language()).unwrap();
    assert!(count_conflicts(&rr).reduce_reduce > 0);

    let input = "if a then if b then other else other";
    let expected = IfThen(
        (),
        Box::new(Var("a".into())),
        (),
        Box::new(IfThenElse(
            (),
            Box::new(Var("b".into())),
            (),
            Box::new(Other(())),
            (),
            Box::new(Other(())),
        )),
    );
    let direct = exactly(&CONFLICTED, || conditional::parse(input)).unwrap();
    assert_eq!(direct, expected);
    let doc = exactly(&CONFLICTED, || conditional::parse_document(input)).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert_eq!(doc.tree().root().kind_name(), Some("source_file"));
    assert_eq!(doc.tree().root().byte_range(), 0..input.len());
    assert_eq!(
        exactly(&[], || doc.ast::<conditional::Statement>()).unwrap(),
        expected
    );
    let selected = exactly(&CONFLICTED, || rr::parse("x")).unwrap();
    let doc = exactly(&CONFLICTED, || rr::parse_document("x")).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert_eq!(doc.tree().root().byte_range(), 0..1);
    assert_eq!(exactly(&[], || doc.ast::<rr::Choice>()).unwrap(), selected);
    assert!(matches!(selected, rr::Choice::FromA(_)));
    #[cfg(feature = "glr")]
    {
        let [summary] = doc.ambiguities() else {
            panic!("one ambiguity required")
        };
        assert_eq!(summary.span, 0..1);
        assert_eq!(summary.selected, Some(0));
        assert_eq!(
            summary.selection_reason,
            adze::glr_parser::SelectionReason::StableStructuralTieBreak
        );
        assert_eq!(summary.alternatives.len(), 2);
        for (index, alternative) in summary.alternatives.iter().enumerate() {
            assert_eq!(alternative.index, index);
            assert_eq!(alternative.span, 0..1);
            assert!(!alternative.in_error);
            assert_eq!((alternative.cost, alternative.dynamic_precedence), (0, 0));
        }
    }
    #[cfg(not(feature = "glr"))]
    assert!(doc.ambiguities().is_empty());
}

#[derive(Debug, PartialEq)]
struct Hint<const CLAIMS_CONFLICT: bool>(usize, usize);

impl<const CLAIM: bool> Extract<Self> for Hint<CLAIM> {
    type LeafFn = ();
    const HAS_CONFLICTS: bool = CLAIM;
    fn extract(node: Option<&ParsedNode>, _: &[u8], _: usize, _: Option<&()>) -> Self {
        let node = node.expect("valid complete input must supply a root");
        Self(node.start_byte, node.end_byte)
    }
}

#[test]
fn test_inverted_hint_cannot_override_decoded_table() {
    let sr = counted::START_IDENTITY
        .decode_for(counted::language())
        .unwrap();
    assert!(count_conflicts(&sr).shift_reduce > 0);
    let clean = arithmetic::START_IDENTITY
        .decode_for(arithmetic::language())
        .unwrap();
    let summary = count_conflicts(&clean);
    assert_eq!((summary.shift_reduce, summary.reduce_reduce), (0, 0));
    let input = "7+2";
    let deterministic = exactly(&LR, || {
        parse_with_identity::<Hint<true>>(
            input,
            arithmetic::language(),
            Some(&arithmetic::START_IDENTITY),
        )
    })
    .unwrap();
    let ambiguous = exactly(&CONFLICTED, || {
        parse_with_identity::<Hint<false>>(
            input,
            counted::language(),
            Some(&counted::START_IDENTITY),
        )
    })
    .unwrap();
    assert_eq!(deterministic, Hint(0, 3));
    assert_eq!(ambiguous, Hint(0, 3));
}

#[test]
fn test_lr_generated_lexer_success_requires_a_valid_terminal_range() {
    use adze::lex::TsLexer;
    use adze::pure_parser::{Parser, TSLexState};
    use core::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    #[derive(Debug)]
    struct Counted;
    impl Extract<Self> for Counted {
        type LeafFn = ();
        fn extract(_: Option<&ParsedNode>, _: &[u8], _: usize, _: Option<&()>) -> Self {
            CALLS.fetch_add(1, Ordering::SeqCst);
            Counted
        }
    }

    unsafe extern "C" fn ignore_later_marks(_: *mut TsLexer) {}
    unsafe extern "C" fn controlled(ptr: *mut c_void, mode: TSLexState) -> bool {
        let language = arithmetic::language();
        // SAFETY: the parser supplies the live lexer until the callback returns.
        unsafe {
            let lex = ptr.cast::<TsLexer>();
            let byte = ((*lex).lookahead)(lex) as u8;
            if matches!(byte, b'4' | b'9') {
                if byte == b'4' {
                    ((*lex).mark_end)(lex);
                }
                // The ordinary number lexer now reads ahead beyond an
                // explicit empty mark (4), or without any mark at all (9).
                (*lex).mark_end = ignore_later_marks;
            }
            match byte {
                // A complete multi-byte token maps to the plus column
                // where the parser expects a number.
                0xe2 => {
                    while ((*lex).lookahead)(lex) == 0xe2 {
                        for _ in 0..3 {
                            ((*lex).advance)(lex, false);
                        }
                    }
                    ((*lex).mark_end)(lex);
                    (*lex).result_symbol = 1;
                    true
                }
                b'2' | b'3' | b'5' | b'6' | b'7' | 0xce | 0xf0 => {
                    if byte != b'7' {
                        ((*lex).advance)(lex, false);
                    }
                    (*lex).result_symbol = match byte {
                        b'2' => u16::MAX - 1,
                        b'3' => u16::MAX,
                        b'5' => (language.token_count + language.external_token_count) as u16,
                        b'6' => language.eof_symbol,
                        // The typed arithmetic fixture's number column.
                        0xce | 0xf0 => 2,
                        _ => 1,
                    };
                    true
                }
                _ => language.lex_fn.is_some_and(|scan| scan(ptr, mode)),
            }
        }
    }
    let mut language = *arithmetic::language();
    language.lex_fn = Some(controlled);
    let language = Box::leak(Box::new(language));
    let mut identity = arithmetic::START_IDENTITY;
    identity.language = language;
    let typed = |source| {
        exactly(&LR, || {
            parse_with_identity::<Counted>(source, language, Some(&identity))
        })
    };
    let document = |source| {
        exactly(&LR, || {
            parse_document_with_identity(source, language, Some(&identity), "controlled")
        })
    };
    let mut parser = Parser::new();
    parser.set_language(language).unwrap();
    for (source, at, detail) in [
        ("4", 0, "zero-width"),
        ("1+\t\r\n4", 5, "zero-width"),
        ("1+2", 2, "symbol"),
        ("1+3", 2, "symbol"),
        ("1+5", 2, "symbol"),
        ("1+6", 2, "EOF"),
        ("1+7", 2, "zero-width"),
        ("1+λ", 2, "range"),
        ("1+🦀", 2, "range"),
    ] {
        CALLS.store(0, Ordering::SeqCst);
        let direct = typed(source);
        let doc = document(source);
        assert!(
            direct.is_err() && doc.is_err() && CALLS.load(Ordering::SeqCst) == 0,
            "{source:?} typed={direct:?} document={:?} conversions={}",
            doc.as_ref().map(|view| view.outcome()),
            CALLS.load(Ordering::SeqCst)
        );
        let Err(diagnostics) = doc else {
            unreachable!()
        };
        for errors in [direct.unwrap_err(), diagnostics] {
            let [error] = errors.as_slice() else {
                panic!("one hard error required")
            };
            assert!(matches!(
                error.reason,
                ParseErrorReason::InvalidLexerResult(_)
            ));
            assert_eq!(error.byte_span(), at..at);
            assert!(error.expected.is_empty());
            assert!(error.to_string().contains(detail), "{source:?} {error}");
        }
        let failure = parser.parse_string(source);
        assert!(failure.root.is_none());
        assert_eq!(failure.errors.len(), 1);
        assert_eq!(failure.errors[0].position, at);
        assert!(parser.parse_string("1+9").errors.is_empty());
        typed("1+9").unwrap();
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(document("1+9").unwrap().outcome(), ParseOutcome::Complete);
    }
    // Byte callers can intentionally accept non-UTF-8 data.
    let binary = parser.parse_bytes(&[0xce]);
    assert!(binary.errors.is_empty(), "{:?}", binary.errors);
    assert_eq!(binary.root.unwrap().end_byte(), 1);
    let failed = parser.parse_bytes(b"4");
    assert!(failed.root.is_none() && failed.errors.len() == 1);
    assert!(parser.parse_bytes(b"9").errors.is_empty());

    CALLS.store(0, Ordering::SeqCst);
    let Err(issues) = document("1+@4") else {
        panic!("cannot recover past an invalid callback")
    };
    for errors in [issues, typed("1+@4").unwrap_err()] {
        let [syntax, callback] = errors.as_slice() else {
            panic!("{errors:?}")
        };
        assert!(matches!(
            syntax.reason,
            ParseErrorReason::UnexpectedToken(_)
        ));
        assert_eq!(syntax.byte_span(), 2..3);
        assert!(matches!(
            callback.reason,
            ParseErrorReason::InvalidLexerResult(_)
        ));
        assert_eq!(callback.byte_span(), 3..3);
    }
    assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    // An ordinary syntax error cannot restart lexing inside a token.
    for (unexpected, end) in [("∑1", 3), ("∑∑1", 6)] {
        let raw = parser.parse_string(unexpected);
        assert_eq!(raw.errors.len(), 1, "{:?}", raw.errors);
        let errors = typed(unexpected).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 0..end);
        let view = document(unexpected).unwrap();
        assert_eq!(view.diagnostics().len(), 1);
        assert_eq!(view.diagnostics()[0].byte_span(), 0..end);
    }
    assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    // True no-match still yields source diagnostics.
    for source in ["1+@", "1+\0"] {
        CALLS.store(0, Ordering::SeqCst);
        let errors = typed(source).unwrap_err();
        assert_eq!(errors[0].byte_span(), 2..3);
        assert_ne!(document(source).unwrap().outcome(), ParseOutcome::Complete);
        assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn test_rejected_identity_cannot_start_a_parser_or_extract() {
    let language = counted::language();
    for (identity, reason) in [
        (None, NativeIdentityError::Unavailable),
        (
            Some(&arithmetic::START_IDENTITY),
            NativeIdentityError::LanguageMismatch,
        ),
    ] {
        let typed = exactly(&[], || {
            parse_with_identity::<Hint<true>>("1", language, identity)
        });
        let document = exactly(&[], || {
            parse_document_with_identity("1", language, identity, "invalid")
        });
        for errors in [typed.unwrap_err(), document.unwrap_err()] {
            assert_eq!(errors.len(), 1);
            assert!(
                matches!(&errors[0].reason, ParseErrorReason::InvalidLanguageIdentity(r) if *r == reason)
            );
            assert_eq!(errors[0].byte_span(), 0..0);
        }
    }
}

#[test]
fn test_conflicted_stack_limit_cannot_trigger_an_lr_retry() {
    let input = ["1"; 200].join("+");
    let typed = exactly(&CONFLICTED, || counted::parse(&input));
    let document = exactly(&CONFLICTED, || counted::parse_document(&input)).unwrap();
    let retained = exactly(&[], || document.ast::<counted::Expr>());
    #[cfg(feature = "glr")]
    {
        assert_eq!(document.outcome(), ParseOutcome::Failed);
        for errors in [typed.unwrap_err(), retained.unwrap_err()] {
            assert_eq!(errors.len(), 1);
            assert!(matches!(
                errors[0].reason,
                ParseErrorReason::GlrStackLimit { limit: 1_048_576 }
            ));
            assert_eq!(errors[0].byte_span(), 369..369);
        }
    }
    #[cfg(not(feature = "glr"))]
    {
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        let leaf = || counted::Expr::Number(1);
        let expected = (1..200).fold(leaf(), |right, _| {
            counted::Expr::Binary(Box::new(leaf()), "+".into(), Box::new(right))
        });
        assert_eq!(typed.unwrap(), expected);
        assert_eq!(retained.unwrap(), expected);
    }
}

#[test]
fn test_generated_documents_share_one_source_index() {
    use adze::__private::engine_observation::document_index_counts;
    use adze::document::{DocumentPoint, PointRange};

    fn point(text: &str, at: usize) -> DocumentPoint {
        let prefix = &text.as_bytes()[..at];
        let row = prefix.iter().filter(|&&b| b == b'\n').count();
        let column = prefix.iter().rev().take_while(|&&b| b != b'\n').count();
        DocumentPoint {
            row: row as u32,
            column: column as u32,
        }
    }
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    let mut scans = Vec::new();
    let mut check = |input: &str, events: &[Event], parse: Parse| {
        let before = document_index_counts();
        let document = exactly(events, || parse(input)).unwrap();
        let after = document_index_counts();
        let outcome = document.outcome();
        let observed = (after.0 - before.0, after.1 - before.1);
        if observed != (1, input.len()) {
            scans.push((
                format!("{events:?} {input:?} {outcome:?}"),
                observed,
                input.len(),
            ));
        }
        assert_eq!(document.tree().root().kind_name(), Some("source_file"));
        assert_eq!(
            document.diagnostics().is_empty(),
            outcome == ParseOutcome::Complete
        );
        let expected = |range: std::ops::Range<usize>| PointRange {
            start: point(input, range.start),
            end: point(input, range.end),
        };
        for diagnostic in document.diagnostics() {
            assert_eq!(diagnostic.point_range, expected(diagnostic.byte_span()));
        }
        for i in 0..document.tree().node_count() {
            let node = document
                .tree()
                .node(adze::document::NodeId::new(i))
                .unwrap();
            assert_eq!(node.point_range(), expected(node.byte_range()));
        }
        assert_eq!(document_index_counts(), after);
        outcome
    };
    assert_eq!(
        check("1 +\n 2", &LR, arithmetic::parse_document),
        ParseOutcome::Complete
    );
    // The first operand survives each of the later mistakes.
    for (input, outcome) in [
        ("", ParseOutcome::Failed),
        ("1 +\n", ParseOutcome::Recovered),
        ("1 +\né", ParseOutcome::Recovered),
        ("1+\0", ParseOutcome::Recovered),
    ] {
        assert_eq!(check(input, &LR, arithmetic::parse_document), outcome);
    }
    #[cfg(feature = "glr")]
    for (input, outcome) in [
        ("7 + 7", ParseOutcome::Complete),
        ("7 +\r\n  ", ParseOutcome::Recovered),
        ("7 +\r\n 🦀", ParseOutcome::Recovered),
        ("7 +\0", ParseOutcome::Recovered),
        ("🦀", ParseOutcome::Failed),
    ] {
        assert_eq!(check(input, &CONFLICTED, counted::parse_document), outcome);
    }
    assert!(
        scans.is_empty(),
        "unexpected index builds or byte visits: {scans:?}"
    );
}

#[test]
fn test_failure_reuse_and_conversion_do_not_retry() {
    for source in ["7+7", "7+\0", "7+λ", "7+", "7+7"] {
        let direct = exactly(&CONFLICTED, || counted::parse(source));
        let doc = exactly(&CONFLICTED, || counted::parse_document(source)).unwrap();
        let retained = exactly(&[], || doc.ast::<counted::Expr>());
        if source == "7+7" {
            let expected = counted::Expr::Binary(
                Box::new(counted::Expr::Number(7)),
                "+".into(),
                Box::new(counted::Expr::Number(7)),
            );
            assert_eq!(direct.unwrap(), expected);
            assert_eq!(retained.unwrap(), expected);
            assert_eq!(doc.outcome(), ParseOutcome::Complete);
        } else {
            assert_ne!(doc.outcome(), ParseOutcome::Complete);
            assert_eq!(doc.diagnostics()[0].byte_span(), 2..source.len());
            for errors in [direct.unwrap_err(), retained.unwrap_err()] {
                assert_eq!(errors[0].byte_span(), 2..source.len());
            }
        }
    }
    let overflow = "2147483648";
    let doc = exactly(&CONFLICTED, || counted::parse_document(overflow)).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    for errors in [
        exactly(&CONFLICTED, || counted::parse(overflow)).unwrap_err(),
        exactly(&[], || doc.ast::<counted::Expr>()).unwrap_err(),
    ] {
        assert_eq!(errors.len(), 1);
        assert!(matches!(
            &errors[0].reason,
            ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(errors[0].byte_span(), 0..10);
    }
}

/// A distinct positive witness prevents a feature-unified GLR build from
/// satisfying the LR-only job with the shared test names.
#[cfg(not(feature = "glr"))]
#[test]
fn test_lr_only_conflicted_tail_preserves_conversion_span() {
    let input = " 7 + 2147483648\t";
    let doc = exactly(&LR, || counted::parse_document(input)).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert!(doc.ambiguities().is_empty());
    assert!(doc.diagnostics().is_empty());
    for errors in [
        exactly(&LR, || counted::parse(input)).unwrap_err(),
        exactly(&[], || doc.ast::<counted::Expr>()).unwrap_err(),
    ] {
        let [error] = errors.as_slice() else {
            panic!("one conversion error required")
        };
        assert!(matches!(
            error.reason,
            ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(error.byte_span(), 5..15);
    }
    assert_eq!(
        exactly(&LR, || counted::parse("7")).unwrap(),
        counted::Expr::Number(7)
    );
}

#[cfg(feature = "glr")]
#[test]
fn test_conflicted_missing_mode_table_rejects_before_execution() {
    let mut raw = *rr::language();
    raw.lex_modes = std::ptr::null();
    let language = Box::leak(Box::new(raw));
    let mut identity = rr::START_IDENTITY;
    identity.language = language;
    let events = [Event::Selected(EngineDispatch::UnsupportedConflictedTable)];
    for source in ["x", "😀"] {
        let typed = exactly(&events, || {
            parse_with_identity::<Hint<true>>(source, language, Some(&identity))
        });
        let document = exactly(&events, || {
            parse_document_with_identity(source, language, Some(&identity), "no_modes")
        });
        for errors in [typed.unwrap_err(), document.unwrap_err()] {
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), 0..0);
            assert!(errors[0].expected.is_empty());
            assert!(matches!(
                errors[0].reason,
                ParseErrorReason::UnsupportedConflictedTable
            ));
        }
    }
}

#[cfg(feature = "glr")]
#[test]
fn test_external_masks_cannot_authorize_guessed_generated_modes() {
    use adze::glr_streaming_runtime::{
        prepare_streaming_parse_table,
        should_route_conflict_table_through_streaming_driver as routable,
    };
    use adze_python_subset::grammar as py;
    let source = "x = 1 + 2\nπ=3.14\n";
    let original = py::START_IDENTITY.decode_for(py::language()).unwrap();
    assert!(routable(py::language(), &original));
    let valid = exactly(&CONFLICTED, || py::parse_document(source)).unwrap();
    assert_eq!(valid.outcome(), ParseOutcome::Complete);
    // With complete action rows, reconstruction can now produce the
    // very same numbers. These are still private names of lexer arms.
    // Exchange two names in *both* a working scanner and its mode table
    // to force the discrepancy independently of incidental numbering.
    use adze::pure_parser::{TSLanguage, TSLexState};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    fn swap(id: u16) -> u16 {
        match id {
            0 => 1,
            1 => 0,
            _ => id,
        }
    }
    unsafe extern "C" fn renamed(lexer: *mut std::ffi::c_void, mut mode: TSLexState) -> bool {
        CALLS.fetch_add(1, Ordering::SeqCst);
        mode.lex_state = swap(mode.lex_state);
        // SAFETY: forward the original callback argument and undo the
        // bijection before indexing the real generated lexer.
        py::language()
            .lex_fn
            .is_some_and(|lex| unsafe { lex(lexer, mode) })
    }
    let modes: Vec<_> = original
        .lex_modes
        .iter()
        .map(|mode| TSLexState {
            lex_state: swap(mode.lex_state),
            external_lex_state: mode.external_lex_state,
        })
        .collect();
    assert_eq!(modes.len(), py::language().state_count as usize);
    let alternate: &'static TSLanguage = Box::leak(Box::new(TSLanguage {
        lex_modes: modes.leak().as_ptr(),
        lex_fn: Some(renamed),
        ..*py::language()
    }));
    let mut identity = py::START_IDENTITY;
    identity.language = alternate;
    let alternate_table = identity.decode_for(alternate).unwrap();
    assert!(routable(alternate, &alternate_table));
    let clean = exactly(&CONFLICTED, || {
        parse_document_with_identity(source, alternate, Some(&identity), "python")
    })
    .unwrap();
    assert_eq!(clean.outcome(), ParseOutcome::Complete);
    assert_eq!(clean.tree().root().byte_range(), 0..source.len());
    assert!(CALLS.swap(0, Ordering::SeqCst) > 0);

    for (complete, expected, changed) in [
        (py::language(), &original.lex_modes, false),
        (alternate, &alternate_table.lex_modes, true),
    ] {
        let language: &'static TSLanguage = Box::leak(Box::new(TSLanguage {
            lex_modes: std::ptr::null(),
            ..*complete
        }));
        identity.language = language;
        let table = identity.decode_for(language).unwrap();
        let prepared = prepare_streaming_parse_table(language, table.clone());
        assert_eq!(prepared.lex_modes.len(), expected.len());
        assert!(
            prepared
                .lex_modes
                .iter()
                .any(|mode| mode.external_lex_state != 0)
        );
        if changed {
            assert!(
                prepared
                    .lex_modes
                    .iter()
                    .zip(expected)
                    .any(|(a, b)| a.lex_state != b.lex_state)
            );
        }
        assert!(!routable(language, &table));
        let events = [Event::Selected(EngineDispatch::UnsupportedConflictedTable)];
        let typed = exactly(&events, || {
            parse_with_identity::<Hint<false>>(source, language, Some(&identity))
        });
        let document = exactly(&events, || {
            parse_document_with_identity(source, language, Some(&identity), "python")
        });
        for errors in [typed.unwrap_err(), document.unwrap_err()] {
            assert_eq!(errors.len(), 1);
            assert!(matches!(
                errors[0].reason,
                ParseErrorReason::UnsupportedConflictedTable
            ));
            assert_eq!(errors[0].byte_span(), 0..0);
        }
        assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    }
}

#[cfg(feature = "glr")]
#[test]
fn test_synthetic_missing_lexer_is_confined_to_legacy_route() {
    let mut raw = *rr::language();
    raw.lex_fn = None;
    let language = Box::leak(Box::new(raw));
    let mut identity = rr::START_IDENTITY;
    identity.language = language;
    let events = [
        Event::Selected(EngineDispatch::LegacyGlrWithoutLexFn),
        Event::TokenInput,
    ];
    let typed = exactly(&events, || {
        parse_with_identity::<Hint<false>>("x", language, Some(&identity))
    });
    let document = exactly(&events, || {
        parse_document_with_identity("x", language, Some(&identity), "no_lexer")
    });
    assert_eq!(typed.unwrap(), Hint(0, 1));
    let document = document.unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_eq!(document.tree().root().byte_range(), 0..1);
    assert!(document.diagnostics().is_empty());

    // Older adapters supply a raw language without a checked identity.
    let raw_value = exactly(&events, || {
        adze::__private::parse::<Hint<false>>("x", || language)
    });
    assert_eq!(raw_value.unwrap(), Hint(0, 1));
    let raw_doc = exactly(&events, || {
        adze::__private::parse_document("x", || language, "raw")
    })
    .unwrap();
    assert_eq!(raw_doc.outcome(), ParseOutcome::Complete);
    assert_eq!(raw_doc.ambiguities(), document.ambiguities());

    struct MustNotExtract;
    impl Extract<Self> for MustNotExtract {
        type LeafFn = ();
        fn extract(_: Option<&ParsedNode>, _: &[u8], _: usize, _: Option<&()>) -> Self {
            panic!("invalid input reached extraction");
        }
    }

    // Keep both branches and the same winning value. The compatibility
    // lexer skips leading whitespace. The selected span must exclude it.
    for (input, span) in [("x", 0..1), (" x", 1..2)] {
        let value = exactly(&events, || {
            parse_with_identity::<rr::Choice>(input, language, Some(&identity))
        })
        .unwrap();
        assert!(matches!(value, rr::Choice::FromA(_)));
        let doc = exactly(&events, || {
            parse_document_with_identity(input, language, Some(&identity), "no_lexer")
        })
        .unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert_eq!(doc.tree().root().byte_range(), 0..input.len());
        assert_eq!(exactly(&[], || doc.ast::<rr::Choice>()).unwrap(), value);
        let [summary] = doc.ambiguities() else {
            panic!("the reduce/reduce conflict must survive the fixed lexer")
        };
        assert_eq!(summary.span, span);
        assert_eq!(summary.selected, Some(0));
        assert_eq!(
            summary.selection_reason,
            adze::glr_parser::SelectionReason::StableStructuralTieBreak
        );
        assert_eq!(summary.alternatives.len(), 2);
        for (index, alternative) in summary.alternatives.iter().enumerate() {
            assert_eq!(alternative.index, index);
            assert_eq!(alternative.span, span);
            assert!(!alternative.in_error);
            assert_eq!((alternative.cost, alternative.dynamic_precedence), (0, 0));
        }
    }

    // A lexical refusal precedes the driver. A second real token and a
    // short root fail inside the token route. No case may retry a parser.
    let lex_only = &events[..1];
    for (input, span, found, observed) in [
        ("xλx", 1..3, "λ", lex_only),
        ("x\0", 1..2, "\0", lex_only),
        ("x\r\n🦀", 3..7, "🦀", lex_only),
        ("?x", 0..1, "?", lex_only),
        ("xx", 1..2, "x", &events),
        ("x x", 2..3, "x", &events),
        ("x ", 1..2, " ", &events),
        (" x ", 2..3, " ", &events),
    ] {
        let Err(errors) = exactly(observed, || {
            parse_with_identity::<MustNotExtract>(input, language, Some(&identity))
        }) else {
            panic!("accepted invalid input {input:?}");
        };
        assert_eq!(errors.len(), 1);
        assert!(matches!(
            errors[0].reason,
            ParseErrorReason::UnexpectedToken(_)
        ));
        assert_eq!(errors[0].byte_span(), span);
        let failed = exactly(observed, || {
            parse_document_with_identity(input, language, Some(&identity), "no_lexer")
        })
        .unwrap();
        assert_eq!(failed.outcome(), ParseOutcome::Failed);
        assert!(failed.tree().has_errors());
        let [diagnostic] = failed.diagnostics() else {
            panic!("one native rejection for {input:?}")
        };
        assert_eq!(diagnostic.byte_span(), span);
        assert_eq!(diagnostic.found.as_deref(), Some(found));
        assert_eq!(diagnostic.expected, errors[0].expected);
        let ast = exactly(&[], || failed.ast::<rr::Choice>()).unwrap_err();
        assert_eq!(ast[0].byte_span(), span);
    }

    // The driver can insert the missing terminal on EOF. Both typed
    // callers must reject this recovery without invoking user code.
    for input in ["", " "] {
        let end = input.len();
        let Err(errors) = exactly(&events, || {
            parse_with_identity::<MustNotExtract>(input, language, Some(&identity))
        }) else {
            panic!("empty input yielded a value");
        };
        let doc = exactly(&events, || {
            parse_document_with_identity(input, language, Some(&identity), "no_lexer")
        })
        .unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Recovered);
        assert!(doc.tree().has_errors());
        let [diagnostic] = doc.diagnostics() else {
            panic!("one missing token")
        };
        assert_eq!(diagnostic.byte_span(), end..end);
        assert_eq!(diagnostic.expected, ["x"]);
        assert_eq!(diagnostic.related_nodes.len(), 1);
        let ast = exactly(&[], || doc.ast::<rr::Choice>()).unwrap_err();
        for rejected in [errors, ast] {
            assert_eq!(rejected.len(), 1);
            assert!(matches!(
                rejected[0].reason,
                ParseErrorReason::UnexpectedEof
            ));
            assert_eq!(rejected[0].byte_span(), end..end);
            assert_eq!(rejected[0].expected, ["x"]);
        }
    }
}

#[test]
fn test_scoped_observation_detects_every_attempt_and_isolates_threads() {
    let rendezvous = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        s.spawn(|| {
            exactly(&LR, || {
                rendezvous.wait();
                arithmetic::parse("3").unwrap();
            })
        });
        exactly(&CONFLICTED, || {
            rendezvous.wait();
            counted::parse("8").unwrap();
        });
    });
    let ((), attempts) = observe(|| {
        arithmetic::parse("2").unwrap();
        exactly(&CONFLICTED, || counted::parse("9")).unwrap();
        counted::parse("8").unwrap();
    });
    assert_eq!(attempts, [LR, CONFLICTED].concat());
}
