//! Native GLR failure facts (#1030): a streaming-routed conflicted grammar
//! with a counted fallible (`try_transform`) leaf must surface the native
//! selected-tree conversion error exactly once.
//!
//! The fixture grammar (`adze_example::native_failure_facts_1030`) mirrors
//! `ambiguous_expr` so it keeps genuine shift/reduce conflicts and routes
//! through the stack-aware streaming driver; its only difference is a
//! counted `try_transform` number leaf. These tests check, in
//! clean -> failure -> clean order:
//!
//! 1. `parse()` and document-AST projection each invoke extraction exactly
//!    once with an identical `ConversionFailed` message and byte span.
//! 2. The route observation proves the streaming driver executed.
//! 3. A clean parse after the failure still succeeds with a single
//!    conversion call (counter/reset hygiene).
//! 4. Input failures block even an open extractor that always succeeds.
//!    Driver failures return their own class before document construction.

#![cfg(all(feature = "pure-rust", feature = "glr", feature = "runtime-e2e"))]

use std::sync::atomic::Ordering;

use adze::errors::ParseErrorReason;
use adze::glr_streaming_runtime::{TrueGlrParseRoute, last_true_glr_parse_route};
use adze_example::native_failure_facts_1030::NATIVE_FAILURE_FACTS_1030_CALLS;
use adze_example::native_failure_facts_1030::grammar;
use adze_example::native_failure_facts_1030::grammar::Expr;

const OVERFLOW_SOURCE: &str = "2147483648";

/// One physical EOF needs several successive repairs. Only the first
/// insertion was expected in the original state. Keep every linked
/// missing node, without repeating that initial diagnostic.
#[cfg(feature = "serialization")]
#[test]
fn streaming_nested_recovery_keeps_each_related_missing_node() {
    use adze::document::{NodeId, ParseOutcome};
    use adze_example::dangling_else::grammar::{self as nested, Statement};

    let clean = "if a then if b then other else other";
    let expected_tree = nested::parse(clean).unwrap();
    for (source, byte, expected, count) in [
        ("if a then if\r\n\t", 15, "identifier", 3),
        ("if a then if b\r\n\t", 17, "then", 2),
    ] {
        assert_eq!(source.len(), byte);
        let check = |errors: Vec<adze::errors::ParseError>| {
            let [error] = errors.as_slice() else {
                panic!("one native failure frontier required")
            };
            assert!(matches!(error.reason, ParseErrorReason::UnexpectedEof));
            assert_eq!(error.byte_span(), byte..byte);
            assert_eq!(error.expected, [expected]);
        };
        check(nested::parse(source).unwrap_err());
        assert_eq!(
            last_true_glr_parse_route(),
            Some(TrueGlrParseRoute::StreamingDriver)
        );
        let doc = nested::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Recovered);
        assert_eq!(doc.tree().error_count(), 1);
        assert_eq!(doc.metadata().error_count, 1);
        let [diagnostic] = doc.diagnostics() else {
            panic!("one native diagnostic required")
        };
        let mut ids = Vec::new();
        for i in 0..doc.tree().node_count() {
            let id = NodeId::new(i);
            let node = doc.tree().node(id).unwrap();
            if node.is_missing() || node.is_error() {
                assert!(node.is_missing() && node.is_error() && node.is_terminal());
                assert_eq!(node.byte_range(), byte..byte);
                ids.push(id);
            }
        }
        assert_eq!(ids.len(), count);
        assert_eq!(diagnostic.related_nodes, ids);
        assert_eq!(diagnostic.byte_span(), byte..byte);
        assert_eq!(diagnostic.expected, [expected]);
        assert_eq!(diagnostic.found.as_deref(), Some("end of input"));
        assert_eq!(diagnostic.message, "unexpected end of input");
        assert_eq!(
            doc.to_json_value()["diagnostics"],
            serde_json::json!([{
                "start_byte":byte, "end_byte":byte,
                "point_range":{"start":{"row":1,"column":1},"end":{"row":1,"column":1}},
                "found":"end of input", "expected":[expected], "message":"unexpected end of input",
                "related_nodes":ids.iter().map(|id| id.as_usize()).collect::<Vec<_>>()
            }])
        );
        check(doc.ast::<Statement>().unwrap_err());
        for id in ids {
            check(doc.ast_from_node::<Statement>(id).unwrap_err());
        }
        let repaired = nested::parse_document(clean).unwrap();
        assert_eq!(repaired.outcome(), ParseOutcome::Complete);
        assert!(repaired.diagnostics().is_empty());
        assert_eq!(repaired.ast::<Statement>().unwrap(), expected_tree);
    }
}

/// Exercise the public open trait. Unlike a rejecting converter this
/// extractor would succeed on every supplied node, including an error.
#[cfg(feature = "serialization")]
#[test]
fn streaming_document_json_blocks_open_extraction_before_conversion() {
    use adze::document::{NodeId, ParseOutcome};
    use std::sync::atomic::AtomicUsize;
    static OPEN_CALLS: AtomicUsize = AtomicUsize::new(0);

    #[derive(Debug)]
    struct AlwaysSucceeds;
    impl adze::Extract<Self> for AlwaysSucceeds {
        type LeafFn = ();
        fn extract(
            _: Option<&adze::pure_parser::ParsedNode>,
            _: &[u8],
            _: usize,
            _: Option<&()>,
        ) -> Self {
            OPEN_CALLS.fetch_add(1, Ordering::SeqCst);
            Self
        }
    }

    let _guard = lock_calls();
    reset_calls();
    let clean = grammar::parse_document("7 + 2").unwrap();
    clean.ast::<AlwaysSucceeds>().unwrap();
    clean
        .ast_from_node::<AlwaysSucceeds>(clean.tree().root_id())
        .unwrap();
    assert_eq!(OPEN_CALLS.swap(0, Ordering::SeqCst), 2);
    assert_eq!(calls(), 0);

    for (source, span, row, col, token) in [
        ("7 +", 3..3, 0, 3, None),
        ("7 +\r\n  ", 7..7, 1, 2, None),
        ("7 + + 2", 4..5, 0, 4, Some("+")),
        ("7 +\r\n λ", 6..8, 1, 1, Some("λ")),
        ("7 +\r\n 🦀", 6..10, 1, 1, Some("🦀")),
        ("7 +\0", 3..4, 0, 3, Some("\0")),
    ] {
        let errors = grammar::parse(source).unwrap_err();
        let [direct] = errors.as_slice() else {
            panic!("one native failure required")
        };
        assert_eq!(direct.byte_span(), span);
        assert_eq!(direct.expected, ["number"]);
        let (outcome, message) = match token {
            None => {
                assert!(matches!(direct.reason, ParseErrorReason::UnexpectedEof));
                (
                    ParseOutcome::Recovered,
                    "unexpected end of input".to_string(),
                )
            }
            Some(found) => {
                assert_eq!(&source[span.clone()], found);
                assert!(
                    matches!(&direct.reason, ParseErrorReason::UnexpectedToken(text)
                    if text == &format!("{found}; expected one of: number"))
                );
                (
                    ParseOutcome::Failed,
                    format!(
                        "unexpected token {found:?}, expected one of: number at bytes {span:?}"
                    ),
                )
            }
        };
        let doc = grammar::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), outcome);
        assert_eq!(doc.metadata().error_count, 1);
        assert_eq!(doc.tree().error_count(), 1);
        let root = doc.tree().root();
        assert_eq!(root.kind_name(), Some("source_file"));
        assert_eq!(root.byte_range(), 0..source.len());
        assert!(root.flags().has_error());

        let [diagnostic] = doc.diagnostics() else {
            panic!("one diagnostic required")
        };
        assert_eq!(diagnostic.byte_span(), span);
        assert_eq!(diagnostic.message, message);
        assert_eq!(diagnostic.expected, ["number"]);
        let found = token.unwrap_or("end of input");
        assert_eq!(diagnostic.found.as_deref(), Some(found));
        let [id] = diagnostic.related_nodes.as_slice() else {
            panic!("one related error node required")
        };
        let related = doc.tree().node(*id).unwrap();
        assert_eq!(related.byte_range(), span);
        assert!(related.flags().is_error());
        assert_eq!(related.flags().is_missing(), token.is_none());

        let json = doc.to_json_value();
        assert_eq!(json["metadata"]["outcome"], outcome.as_str());
        assert_eq!(json["metadata"]["error_count"], 1);
        assert_eq!(json["tree"]["root"]["flags"]["has_error"], true);
        assert_eq!(
            json["diagnostics"],
            serde_json::json!([{
                "start_byte":span.start, "end_byte":span.end,
                "point_range":{"start":{"row":row,"column":col},"end":{"row":row,"column":col+span.len()}},
                "found":found, "expected":["number"], "message":message,
                "related_nodes":[id.as_usize()]
            }])
        );
        assert_eq!(
            grammar::parse_document(source).unwrap().to_json_value(),
            json
        );

        let same_failure = |errors: Vec<adze::errors::ParseError>| {
            let [error] = errors.as_slice() else {
                panic!("one projected failure required")
            };
            assert_eq!(error.byte_span(), span);
            assert_eq!(error.expected, direct.expected);
            assert_eq!(error.to_string(), direct.to_string());
        };
        same_failure(doc.ast::<AlwaysSucceeds>().unwrap_err());
        same_failure(doc.ast::<Expr>().unwrap_err());
        // A clean leaf retained below a recovered root is still part of
        // a malformed document. It cannot opt into partial extraction.
        for index in 0..doc.tree().node_count() {
            let id = NodeId::new(index);
            same_failure(doc.ast_from_node::<AlwaysSucceeds>(id).unwrap_err());
            same_failure(doc.ast_from_node::<Expr>(id).unwrap_err());
        }
        assert_eq!(OPEN_CALLS.load(Ordering::SeqCst), 0);
        assert_eq!(calls(), 0);
    }
    assert_eq!(grammar::parse("7").unwrap(), Expr::Number(7));
    assert_eq!(calls(), 1);
}

/// The generated ABI must distinguish a real no-match from a lexer
/// claiming success without providing a usable token.
#[test]
fn streaming_invalid_lexer_success_is_not_a_source_token() {
    use adze::__private::{parse_document_with_identity, parse_with_identity};
    use adze::lex::TsLexer;
    use adze::pure_parser::TSLexState;
    use core::ffi::c_void;

    unsafe extern "C" fn ignore_later_marks(_: *mut TsLexer) {}

    unsafe extern "C" fn malformed(ptr: *mut c_void, mode: TSLexState) -> bool {
        // SAFETY: the streaming adapter passes its live TsLexer and callbacks.
        unsafe {
            let lex = ptr.cast::<TsLexer>();
            let byte = ((*lex).lookahead)(lex) as u8;
            if byte == b'4' {
                // Mark an empty token, then let the real number lexer
                // read ahead and supply an otherwise valid terminal ID.
                ((*lex).mark_end)(lex);
                (*lex).mark_end = ignore_later_marks;
                return grammar::language()
                    .lex_fn
                    .is_some_and(|scan| scan(ptr, mode));
            }
            if byte != b'1' {
                ((*lex).advance)(lex, false);
            }
            (*lex).result_symbol = match byte {
                b'2' => u16::MAX - 1,
                b'3' => u16::MAX,
                b'5' => {
                    let language = grammar::language();
                    (language.token_count + language.external_token_count) as u16
                }
                b'6' => grammar::language().eof_symbol,
                _ => 1,
            };
        }
        true
    }
    let _guard = lock_calls();
    reset_calls();
    let mut language = *grammar::language();
    assert!(language.token_count + language.external_token_count < language.symbol_count);
    language.lex_fn = Some(malformed);
    let language = Box::leak(Box::new(language));
    let mut identity = grammar::START_IDENTITY;
    identity.language = language;
    for (source, detail) in [
        ("1", "zero-width"),
        ("2", "symbol"),
        ("3", "symbol"),
        ("4", "zero-width"),
        ("5", "symbol"),
        ("6", "EOF"),
        ("λ", "range"),
    ] {
        let err = parse_with_identity::<Expr>(source, language, Some(&identity)).unwrap_err();
        let doc = parse_document_with_identity(source, language, Some(&identity), "malformed");
        let Err(doc_errors) = doc else {
            panic!("invalid lexer success cannot produce a syntax document")
        };
        for errors in [err, doc_errors] {
            let [error] = errors.as_slice() else {
                panic!("one failure required")
            };
            assert_eq!(error.byte_span(), 0..0);
            assert!(error.expected.is_empty());
            assert!(
                matches!(&error.reason, ParseErrorReason::GlrRuntimeFailure(text)
                if text.contains(detail)),
                "{source:?}: {error}"
            );
        }
        assert_eq!(calls(), 0);
    }
    assert_eq!(grammar::parse("42").unwrap(), Expr::Number(42));
    assert_eq!(calls(), 1);
}

/// Inconsistent production data is a driver failure. No source token
/// caused the table to pop four stack entries after one number.
#[test]
fn streaming_inconsistent_rule_is_not_an_input_diagnostic() {
    use adze::__private::{parse_document_with_identity, parse_with_identity};
    use adze::pure_parser::TSRule;
    let _guard = lock_calls();
    reset_calls();
    let mut language = *grammar::language();
    let mut identity = grammar::START_IDENTITY;
    let original = identity.decode_for(grammar::language()).unwrap();
    let rules = original
        .rules
        .iter()
        .map(|rule| TSRule {
            lhs: u16::try_from(original.symbol_to_index[&rule.lhs]).unwrap(),
            rhs_len: 4,
            _pad: 0,
        })
        .collect::<Vec<_>>();
    assert_eq!(rules.len(), language.rule_count as usize);
    language.rules = Box::leak(rules.into_boxed_slice()).as_ptr();
    let language = Box::leak(Box::new(language));
    identity.language = language;
    // The unshifted operator does not advance the checkpoint. The
    // physical EOF after declared extras does.
    for (source, checkpoint) in [("42+7", 2), ("42 +7", 2), ("42\t\r\n", 5)] {
        let direct = parse_with_identity::<Expr>(source, language, Some(&identity)).unwrap_err();
        let retained = parse_document_with_identity(source, language, Some(&identity), "malformed");
        assert_eq!(calls(), 0);
        let Err(errors) = retained else {
            let doc = retained.unwrap();
            panic!(
                "driver failure presented as {:?} syntax: {:?}, typed: {direct:?}",
                doc.outcome(),
                doc.diagnostics()
            );
        };
        for errors in [direct, errors] {
            let [error] = errors.as_slice() else {
                panic!("expected one error")
            };
            assert_eq!(error.byte_span(), checkpoint..checkpoint, "{source:?}");
            assert!(error.expected.is_empty());
            assert!(
                matches!(&error.reason, ParseErrorReason::GlrRuntimeFailure(detail)
            if detail.contains("reduce underflow")),
                "{error}"
            );
            assert!(
                error
                    .to_string()
                    .ends_with(&format!("at bytes {checkpoint}..{checkpoint}"))
            );
        }
    }
    assert_eq!(grammar::parse("42").unwrap(), Expr::Number(42));
    assert_eq!(calls(), 1);
}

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
            span: 3..5,
            expected: &["/[-+*/]/", "end of input"],
            unexpected_eof: false,
            found: "43",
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
