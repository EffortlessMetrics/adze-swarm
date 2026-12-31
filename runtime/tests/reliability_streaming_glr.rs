//! W4 bounded runtime reliability campaign — actual streaming GLR route
//! (#1071 → #879).
//!
//! The legacy fixed-token fuzz target (`runtime/fuzz/fuzz_targets/
//! fuzz_glr_parser.rs`) drives `GLRLexer` + `GLRParser::process_token`. It does
//! *not* exercise the generated stack-aware streaming driver used by
//! conflict-routed generated grammars. This target closes that gap with
//! executed evidence:
//!
//! 1. route witness — the generated conflicted grammar dispatches to
//!    `EngineDispatch::StreamingGlr`, the streaming table predicate agrees, and
//!    the recorded true-GLR route is `StreamingDriver`; a deterministic
//!    grammar is used as the discriminating negative control;
//! 2. determinism — repeated driver executions produce identical selected
//!    subtree fingerprints and identical ambiguity summaries;
//! 3. agreement — the driver's selected root span and ambiguity summary agree
//!    with the generated document for clean seeds, while driver `Ok` on a
//!    truncated input is *not* acceptance;
//! 4. exact NUL/UTF-8 rejection bytes through both the driver and the document;
//! 5. bounded ambiguous-growth refusal — an intentionally ambiguous chain hits
//!    the explicit 1024-active-stack cap as a structured refusal with bounded
//!    wall-clock, never a hang or abort;
//! 6. clean-after-failure reuse of a *reusable* parser instance matches a fresh
//!    instance exactly, for the deterministic generated engine, its byte route
//!    and the batch GLR core (`reset()` is checked).
//! 7. alias projection through the streaming forest → document materializer
//!    (the only canonical route that can carry aliases today; the generated
//!    grammar macros do not emit alias declarations).
//!
//! Not covered here (recorded, not silently dropped): the streaming driver is
//! single-shot by construction — `parse_with_streaming_driver` builds a fresh
//! `Driver` per call — so there is no public reusable streaming instance whose
//! cross-parse state could be probed. Incremental reuse remains outside
//! #1071's scope.

#![cfg(all(feature = "pure-rust", feature = "glr", feature = "runtime-e2e"))]

#[path = "support/reliability_harness.rs"]
mod harness;

use adze::__private::{
    EngineDispatch, align_true_glr_parse_table_to_language_symbols, engine_dispatch_for_language,
};
use adze::decoder::{decode_grammar, decode_parse_table};
use adze::document::ParseOutcome;
use adze::glr_parser::GLRParser;
use adze::glr_streaming_runtime::{
    last_true_glr_parse_route, materialize_streaming_forest_document, parse_with_streaming_driver,
    should_route_conflict_table_through_streaming_driver,
};
use adze::pure_parser::{
    ExternalScanner, Parser as PureParser, TSLanguage, TSLexState, TSParseAction, TSRule,
};
use adze_glr_core::parse_forest::{ERROR_SYMBOL, ErrorMeta, ForestAlternative};
use adze_glr_core::{FirstFollowSets, Forest, ForestNode, ParseForest, build_lr1_automaton};
use adze_ir::Grammar;
use adze_ir::builder::GrammarBuilder;
use harness::{
    DETERMINISM_RUNS, TIME_BOUND, assert_document_invariants, assert_document_invariants_with_root,
    document_fingerprint, parsed_node_fingerprint, replay_order, subtree_fingerprint,
};
use std::collections::HashMap;
use std::ptr;
use std::time::Instant;

use adze_example::native_failure_facts_1030::grammar as cnf;

/// Fixed clean conflicted corpus. `(source, root span)`.
const CONFLICTED_CLEAN: &[(&str, (usize, usize))] = &[
    ("42", (0, 2)),
    ("7 + 2", (0, 5)),
    ("7 + 2 * 3", (0, 9)),
    ("7 + 2 * 3 - 4", (0, 13)),
];

fn cnf_table() -> adze_glr_core::ParseTable {
    decode_parse_table(cnf::language())
}

fn driver(source: &str) -> Result<adze::glr_streaming_runtime::StreamingGlrParseResult, String> {
    parse_with_streaming_driver(
        source,
        cnf::language(),
        cnf_table(),
        &decode_grammar(cnf::language()),
    )
    .map_err(|error| error.to_string())
}

#[test]
fn test_streaming_route_witness_discriminates_engines() {
    let cnf_language = cnf::language();
    let cnf_decoded = decode_parse_table(cnf_language);
    assert_eq!(
        engine_dispatch_for_language(cnf_language),
        EngineDispatch::StreamingGlr,
        "conflicted generated grammar dispatches to the streaming driver"
    );
    assert!(
        should_route_conflict_table_through_streaming_driver(cnf_language, &cnf_decoded),
        "the streaming route predicate agrees with the dispatch"
    );

    // Negative control: a deterministic table does not take this route.
    let det_language = adze_example::typed_ast_contract::grammar::language();
    assert_eq!(
        engine_dispatch_for_language(det_language),
        EngineDispatch::DeterministicLr,
        "the deterministic grammar is the discriminating control"
    );
    assert!(
        !should_route_conflict_table_through_streaming_driver(
            det_language,
            &decode_parse_table(det_language)
        ),
        "the streaming predicate is not vacuously true"
    );

    // Executed witness: after a direct driver call the process records the
    // StreamingDriver route. `record_route` is only ever called from
    // `parse_with_streaming_driver`, so this cannot be satisfied by the
    // deterministic or fixed-token paths.
    let parsed = driver("7 + 2").expect("clean conflicted seed");
    assert_eq!(parsed.root.node.byte_range, 0..5);
    assert_eq!(
        last_true_glr_parse_route(),
        Some(adze::glr_streaming_runtime::TrueGlrParseRoute::StreamingDriver),
        "the executed route is the stack-aware streaming driver"
    );

    // The generated production entry point was already proven to dispatch to
    // the same engine by `engine_dispatch_for_language` above.
    let document = cnf::parse_document("7 + 2").expect("document facts");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_eq!(document.tree().root().byte_range(), 0..5);
    eprintln!(
        "w4-receipt route cnf_dispatch={:?} det_dispatch={:?} recorded={:?}",
        engine_dispatch_for_language(cnf_language),
        engine_dispatch_for_language(det_language),
        last_true_glr_parse_route(),
    );
}

#[test]
fn test_streaming_clean_corpus_is_deterministic_and_agrees_with_documents() {
    /// Root end offset, driver subtree fingerprint, document fingerprint and
    /// optional ambiguity summary (span start/end, alternative count).
    type Baseline = (usize, String, String, Option<(usize, usize, usize)>);

    let started = Instant::now();
    let mut baseline: Vec<Baseline> = Vec::new();

    for &(source, span) in CONFLICTED_CLEAN {
        let parsed = driver(source).unwrap_or_else(|error| panic!("{source:?}: {error}"));
        assert_eq!(
            parsed.root.node.byte_range,
            span.0..span.1,
            "{source:?}: root span"
        );
        let fingerprint = subtree_fingerprint(&parsed.root);
        let ambiguity = parsed.ambiguities.as_ref().map(|summary| {
            (
                summary.span.start,
                summary.span.end,
                summary.alternatives.len(),
            )
        });

        let document = cnf::parse_document(source).expect("document facts");
        assert_eq!(
            document.outcome(),
            ParseOutcome::Complete,
            "{source:?}: clean seed is Complete"
        );
        assert_eq!(
            document.tree().root().byte_range(),
            span.0..span.1,
            "{source:?}: document root span agrees with the driver"
        );
        assert_document_invariants(&document, source, source);
        assert_eq!(
            document.ambiguities().len(),
            usize::from(ambiguity.is_some()),
            "{source:?}: document retains the driver's ambiguity summary count"
        );
        if let (Some((start, end, alternatives)), Some(summary)) =
            (ambiguity, document.ambiguities().first())
        {
            assert_eq!(summary.span, start..end, "{source:?}: summary span");
            assert_eq!(
                summary.alternatives.len(),
                alternatives,
                "{source:?}: alternative count"
            );
        }
        // Typed extraction agrees with the selected document tree.
        let typed = cnf::parse(source).expect("clean seed typed-parses");
        assert_eq!(
            format!("{typed:?}"),
            format!("{:?}", document.ast::<cnf::Expr>().expect("document AST")),
            "{source:?}: parse() and document.ast() agree"
        );

        baseline.push((
            span.1,
            fingerprint,
            document_fingerprint(&document),
            ambiguity,
        ));
    }

    // Repeated + permuted driver/document executions are identical.
    for pass in 0..DETERMINISM_RUNS {
        let mut order = replay_order(CONFLICTED_CLEAN.len());
        if pass % 2 == 0 {
            order.reverse();
        }
        for index in order {
            let (source, span) = CONFLICTED_CLEAN[index];
            let parsed = driver(source).expect("clean conflicted seed");
            assert_eq!(
                subtree_fingerprint(&parsed.root),
                baseline[index].1,
                "{source:?}: driver subtree fingerprint changed on pass {pass}"
            );
            assert_eq!(
                parsed.ambiguities.as_ref().map(|summary| (
                    summary.span.start,
                    summary.span.end,
                    summary.alternatives.len()
                )),
                baseline[index].3,
                "{source:?}: driver ambiguity summary changed on pass {pass}"
            );
            let document = cnf::parse_document(source).expect("document facts");
            assert_eq!(
                document_fingerprint(&document),
                baseline[index].2,
                "{source:?}: document fingerprint changed on pass {pass}"
            );
            assert_eq!(document.tree().root().byte_range(), span.0..span.1);
        }
    }

    let elapsed = started.elapsed();
    assert!(
        elapsed < TIME_BOUND,
        "streaming determinism took {elapsed:?}"
    );
    eprintln!(
        "w4-receipt streaming-determinism seeds={} repeats={} elapsed={elapsed:?}",
        CONFLICTED_CLEAN.len(),
        DETERMINISM_RUNS + 1
    );
}

/// The bare driver reports `Ok` with a partial (or zero-width) selected root on
/// some truncated inputs. That is *not* acceptance: the generated document
/// outcome and `parse()` rejection are the acceptance oracle. This pins the
/// distinction so a future "driver Ok == clean" shortcut fails loudly.
#[test]
fn test_streaming_partial_ok_is_not_acceptance() {
    type Case = (
        &'static str,
        (usize, usize),
        ParseOutcome,
        (usize, usize),
        Option<usize>,
    );
    let cases: &[Case] = &[
        // source, driver Ok span, document outcome, first diagnostic span, driver alternatives
        ("7+", (0, 2), ParseOutcome::Recovered, (2, 2), None),
        ("7 + 2 *", (0, 7), ParseOutcome::Recovered, (7, 7), Some(2)),
        ("   ", (3, 3), ParseOutcome::Failed, (3, 3), None),
        ("", (0, 0), ParseOutcome::Failed, (0, 0), None),
    ];

    for &(source, driver_span, want_outcome, want_diagnostic, want_alternatives) in cases {
        let parsed = driver(source).unwrap_or_else(|error| panic!("{source:?}: {error}"));
        assert_eq!(
            parsed.root.node.byte_range,
            driver_span.0..driver_span.1,
            "{source:?}: bare-driver partial span"
        );
        assert_eq!(
            parsed
                .ambiguities
                .as_ref()
                .map(|summary| summary.alternatives.len()),
            want_alternatives,
            "{source:?}: bare-driver ambiguity size"
        );
        let document = cnf::parse_document(source).expect("document facts");
        assert_eq!(document.outcome(), want_outcome, "{source:?}: outcome");
        assert_eq!(
            document.diagnostics()[0].byte_span(),
            want_diagnostic.0..want_diagnostic.1,
            "{source:?}: exact first diagnostic span"
        );
        let errors = cnf::parse(source).expect_err("truncated input must not typed-parse");
        assert_eq!(
            (errors[0].start, errors[0].end),
            want_diagnostic,
            "{source:?}: parse() rejection span"
        );
        assert_document_invariants(&document, source, source);
    }
    eprintln!(
        "w4-receipt partial-ok cases={} (driver Ok never implies Complete)",
        cases.len()
    );
}

#[test]
fn test_streaming_nul_and_utf8_rejection_is_exact() {
    type Case = (
        &'static str,
        usize,
        ParseOutcome,
        (usize, usize),
        &'static str,
    );
    let cases: &[Case] = &[
        // source, driver rejection byte, document outcome, first diagnostic span, found text
        ("\x00", 0, ParseOutcome::Failed, (0, 1), "\0"),
        ("7\x00+2", 1, ParseOutcome::Recovered, (1, 2), "\0"),
        ("7 + 2\x00", 5, ParseOutcome::Recovered, (5, 6), "\0"),
        ("7 + é", 4, ParseOutcome::Recovered, (4, 6), "é"),
        ("7 + 😀", 4, ParseOutcome::Recovered, (4, 8), "😀"),
        ("@", 0, ParseOutcome::Failed, (0, 1), "@"),
    ];

    for &(source, driver_byte, want_outcome, want_span, want_found) in cases {
        let error = driver(source)
            .err()
            .expect("boundary seed must be rejected by the driver");
        assert_eq!(
            error,
            format!("unexpected token at byte {driver_byte}"),
            "{source:?}: exact driver rejection byte"
        );
        let document = cnf::parse_document(source).expect("document facts");
        assert_eq!(document.outcome(), want_outcome, "{source:?}: outcome");
        assert_eq!(
            document.source_bytes(),
            source.as_bytes(),
            "{source:?}: original bytes preserved (NUL is data)"
        );
        let diagnostic = &document.diagnostics()[0];
        assert_eq!(
            diagnostic.byte_span(),
            want_span.0..want_span.1,
            "{source:?}: exact diagnostic span"
        );
        assert_eq!(
            diagnostic.found.as_deref(),
            Some(want_found),
            "{source:?}: exact offending text"
        );
        assert!(
            source.is_char_boundary(want_span.0) && source.is_char_boundary(want_span.1),
            "{source:?}: rejection span is char-boundary aligned"
        );
        assert_document_invariants(&document, source, source);
    }
    eprintln!("w4-receipt streaming-boundaries cases={}", cases.len());
}

/// The number of complete parses of these chains grows exponentially. The
/// driver must share them, then refuse at its explicit limit with a structured
/// error and bounded wall-clock, never hang or abort.
#[test]
fn test_streaming_ambiguous_growth_is_bounded_by_explicit_stack_limit() {
    // 8 operands: 429 alternatives observed; deterministic across runs.
    let chain8 = ["1"; 8].join("+");
    let first = driver(&chain8).expect("8-operand chain stays under the cap");
    let first_fingerprint = subtree_fingerprint(&first.root);
    let first_alternatives = first
        .ambiguities
        .as_ref()
        .expect("ambiguous chain retains alternatives")
        .alternatives
        .len();
    assert!(
        first_alternatives > 100,
        "8-operand chain is genuinely ambiguous ({first_alternatives} alternatives)"
    );
    for _ in 0..2 {
        let again = driver(&chain8).expect("repeat stays under the cap");
        assert_eq!(
            subtree_fingerprint(&again.root),
            first_fingerprint,
            "ambiguous chain selection is deterministic"
        );
        assert_eq!(
            again
                .ambiguities
                .as_ref()
                .map(|summary| summary.alternatives.len()),
            Some(first_alternatives),
            "ambiguous chain alternative set is deterministic"
        );
    }
    let document8 = cnf::parse_document(&chain8).expect("document facts");
    assert_eq!(document8.outcome(), ParseOutcome::Complete);
    assert_eq!(
        document8
            .ambiguities()
            .first()
            .map(|summary| summary.alternatives.len()),
        Some(first_alternatives),
        "document retains the driver's alternative set"
    );
    assert_eq!(
        format!(
            "{:?}",
            document8.ast::<cnf::Expr>().expect("typed extraction")
        ),
        format!("{:?}", cnf::parse(&chain8).expect("typed parse")),
        "ambiguous chain typed selection agrees"
    );

    // 9 operands have 1,430 parses. Shared stacks keep them all, while the
    // summary lists a bounded number that includes the selected one.
    for operands in [9usize, 12, 16, 60] {
        let source = vec!["1"; operands].join("+");
        let started = Instant::now();
        let parsed = driver(&source).expect("long ambiguous chain parses");
        let elapsed = started.elapsed();
        assert!(
            elapsed < TIME_BOUND,
            "{operands}-operand parse took {elapsed:?}"
        );
        let summary = parsed.ambiguities.expect("the chain stays ambiguous");
        assert_eq!(summary.alternatives.len(), 1024, "{operands} operands");
        // The selected tree sorts first among those listed, as it does when
        // the summary lists every parse.
        assert_eq!(summary.selected, Some(0), "{operands} operands");

        let document = cnf::parse_document(&source).expect("document facts");
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert_eq!(document.ambiguities(), [summary]);
        assert_document_invariants(&document, &source, "cnf:long-chain");
        let right_nested = (1..operands).fold(cnf::Expr::Number(1), |right, _| {
            cnf::Expr::Binary(Box::new(cnf::Expr::Number(1)), "+".into(), Box::new(right))
        });
        assert_eq!(cnf::parse(&source).expect("typed parse"), right_nested);
        assert_eq!(
            document.ast::<cnf::Expr>().expect("typed extraction"),
            right_nested
        );
    }

    // Sharing is polynomial, not free. A long enough chain still refuses.
    {
        let operands = 200usize;
        let source = vec!["1"; operands].join("+");
        let started = Instant::now();
        let error = driver(&source)
            .err()
            .expect("cap must refuse the growing ambiguity");
        let elapsed = started.elapsed();
        // Reaching the limit retains a million links. That is about half a
        // second when optimized, but several in a debug build on a busy host.
        assert!(
            elapsed < 6 * TIME_BOUND,
            "{operands}-operand refusal took {elapsed:?}"
        );
        assert_eq!(
            error,
            "parse error: parse aborted: active stack limit (1048576) exceeded while expanding reduction branches",
            "{operands}-operand refusal is the explicit stack cap, recorded as a refusal"
        );

        let document = cnf::parse_document(&source).expect("document facts");
        assert_eq!(
            document.outcome(),
            ParseOutcome::Failed,
            "{operands}-operand document records the refusal outcome"
        );
        assert_eq!(document.diagnostics().len(), 1);
        let diagnostic = &document.diagnostics()[0];
        assert_eq!(diagnostic.byte_span(), 369..369);
        assert_eq!(diagnostic.found, None);
        assert!(diagnostic.expected.is_empty());
        assert_eq!(
            diagnostic.message,
            "GLR active stack limit (1048576) exceeded at bytes 369..369"
        );
        assert_document_invariants(&document, &source, "cnf:stack-limit");
        let errors = cnf::parse(&source).expect_err("refused parse is not acceptance");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), diagnostic.byte_span());
        assert!(matches!(
            errors[0].reason,
            adze::errors::ParseErrorReason::GlrStackLimit { limit: 1_048_576 }
        ));
    }

    eprintln!(
        "w4-receipt bounded-ambiguity ok_operands=8 alternatives={first_alternatives} parsed_operands=[9,12,16,60] refused_operands=[200]"
    );
}

fn det_parser() -> PureParser {
    let mut parser = PureParser::new();
    parser
        .set_language(adze_example::typed_ast_contract::grammar::language())
        .expect("deterministic generated language");
    parser
}

fn parses_cleanly(parser: &mut PureParser, source: &str) -> String {
    let result = parser.parse_string(source);
    assert!(
        result.errors.is_empty(),
        "{source:?}: expected a clean parse, got {:?}",
        result.errors
    );
    let root = result.root.expect("clean parse has a root");
    parsed_node_fingerprint(&root)
}

#[test]
fn test_clean_after_failure_reuse_matches_fresh_instance() {
    let language = adze_example::typed_ast_contract::grammar::language();
    let mut fresh = det_parser();
    let want = parses_cleanly(&mut fresh, "1 + 2");

    // `reset()` between calls.
    let mut reused = det_parser();
    assert_eq!(parses_cleanly(&mut reused, "1 + 2"), want);
    reused.reset();
    let failure = reused.parse_string("1 +");
    assert!(
        failure.root.is_some_and(|root| root.has_error()) && !failure.errors.is_empty(),
        "failed parse is structured (its partial root is marked)"
    );
    reused.reset();
    assert_eq!(
        parses_cleanly(&mut reused, "1 + 2"),
        want,
        "clean after failure (with reset) matches a fresh instance"
    );

    // No explicit reset: the public parse call must not leak prior state.
    let mut implicit = det_parser();
    assert_eq!(parses_cleanly(&mut implicit, "1 + 2"), want);
    assert!(!implicit.parse_string("1 + @").errors.is_empty());
    assert_eq!(
        parses_cleanly(&mut implicit, "1 + 2"),
        want,
        "clean after failure (without reset) matches a fresh instance"
    );

    // Longer prior input, shorter clean input: catches stale length/EOF state.
    let mut longer_first = det_parser();
    parses_cleanly(&mut longer_first, "1 + 2 + 3 + 4 + 5");
    assert!(longer_first.parse_string("@@@").root.is_none());
    assert_eq!(
        parses_cleanly(&mut longer_first, "1 + 2"),
        want,
        "long-then-failed-then-short matches a fresh instance"
    );

    // Byte route reuse after an invalid-UTF-8 failure.
    let mut bytes = det_parser();
    let invalid = bytes.parse_bytes(b"1 + \xff");
    assert!(!invalid.errors.is_empty());
    assert_eq!(
        parses_cleanly(&mut bytes, "1 + 2"),
        want,
        "clean after invalid-UTF-8 byte failure matches a fresh instance"
    );

    // NUL through the string route then a clean parse.
    let mut nul = det_parser();
    let nul_result = nul.parse_string("1\x00+2");
    assert!(
        !nul_result.errors.is_empty(),
        "embedded NUL is structured, not an EOF truncation"
    );
    assert_eq!(
        parses_cleanly(&mut nul, "1 + 2"),
        want,
        "clean after NUL rejection matches a fresh instance"
    );

    // Batch GLR core reuse on a conflicted table (explicit `GLRParser::reset`).
    let grammar = GrammarBuilder::new("reuse")
        .token("number", r"\d+")
        .token("plus", "+")
        .rule("expr", vec!["expr", "plus", "expr"])
        .rule("expr", vec!["number"])
        .start("expr")
        .build();
    let first_follow = FirstFollowSets::compute(&grammar).expect("fixture FIRST/FOLLOW");
    let table = build_lr1_automaton(&grammar, &first_follow).expect("fixture LR1 automaton");
    let run = |parser: &mut GLRParser, source: &str| -> Result<String, String> {
        let mut lexer = adze::glr_lexer::GLRLexer::new(&grammar, source.to_string())
            .map_err(|error| format!("lexer: {error:?}"))?;
        for token in lexer.tokenize_all() {
            parser.process_token(token.symbol_id, &token.text, token.byte_offset);
        }
        parser.process_eof(source.len());
        parser.finish().map(|root| subtree_fingerprint(&root))
    };
    let mut reused = GLRParser::new(table.clone(), grammar.clone());
    let baseline = run(&mut reused, "1+2").expect("batch clean parse");
    // Longer input, then a hard failure, then the same clean input. `reset()` is
    // the documented reuse contract between parses.
    reused.reset();
    assert!(run(&mut reused, "1+2+3+4").is_ok());
    reused.reset();
    assert!(run(&mut reused, "1++").is_err());
    reused.reset();
    let after = run(&mut reused, "1+2").expect("clean after failure");
    let mut fresh_batch = GLRParser::new(table, grammar.clone());
    let fresh_fingerprint = run(&mut fresh_batch, "1+2").expect("fresh batch parse");
    assert_eq!(
        after, baseline,
        "reused batch parser returns to its clean result"
    );
    assert_eq!(
        after, fresh_fingerprint,
        "clean-after-failure batch parse matches a fresh instance"
    );

    eprintln!(
        "w4-receipt reuse deterministic_engine=5_sequences byte_route=1 batch_glr=1 language_symbols={}",
        language.symbol_count
    );
}

// ---------------------------------------------------------------------------
// Alias projection through the streaming forest → document materializer.
// ---------------------------------------------------------------------------

mod alias_field_fixture {
    use super::*;

    static SYMBOL_NAME_END: &[u8] = b"end\0";
    static SYMBOL_NAME_NUM: &[u8] = b"num\0";
    static SYMBOL_NAME_START: &[u8] = b"start\0";
    static FIELD_NAME_VALUE: &[u8] = b"value\0";

    #[repr(transparent)]
    struct SymbolNames([*const u8; 3]);
    // SAFETY: pointers refer to static NUL-terminated byte literals.
    unsafe impl Sync for SymbolNames {}

    static SYMBOL_NAMES: SymbolNames = SymbolNames([
        SYMBOL_NAME_END.as_ptr(),
        SYMBOL_NAME_NUM.as_ptr(),
        SYMBOL_NAME_START.as_ptr(),
    ]);

    #[repr(transparent)]
    struct FieldNames([*const u8; 1]);
    // SAFETY: pointer refers to a static NUL-terminated byte literal.
    unsafe impl Sync for FieldNames {}

    static FIELD_NAMES: FieldNames = FieldNames([FIELD_NAME_VALUE.as_ptr()]);

    static SYMBOL_METADATA: [u8; 3] = [0x00, 0x03, 0x02];
    static SMALL_PARSE_TABLE: [u16; 8] = [1, 1, 2, 2, 0, 0x8001, 0, 0xFFFF];
    static SMALL_PARSE_TABLE_MAP: [u32; 4] = [0, 4, 6, 8];
    static LEX_MODES: [TSLexState; 3] = [
        TSLexState {
            lex_state: 0,
            external_lex_state: 0,
        },
        TSLexState {
            lex_state: 7,
            external_lex_state: 0,
        },
        TSLexState {
            lex_state: 3,
            external_lex_state: 0,
        },
    ];
    static PUBLIC_SYMBOL_MAP: [u16; 3] = [0, 5, 9];
    static PRIMARY_STATE_IDS: [u16; 3] = [0, 1, 2];
    static PRODUCTION_ID_MAP: [u16; 1] = [0];
    static PRODUCTION_LHS_INDEX: [u16; 1] = [2];
    static TS_RULES: [TSRule; 1] = [TSRule {
        lhs: 2,
        rhs_len: 1,
        _pad: 0,
    }];
    static ALIAS_MAP: [u16; 1] = [0];
    static ALIAS_SEQUENCES: [u16; 1] = [1];
    static FIELD_MAP_SLICES: [u16; 2] = [0, 1];
    static FIELD_MAP_ENTRIES: [u16; 2] = [0, 0];
    static PARSE_ACTIONS: [TSParseAction; 1] = [TSParseAction {
        action_type: 3,
        extra: 0,
        child_count: 1,
        dynamic_precedence: 0,
        symbol: 0,
    }];

    pub static LANGUAGE: TSLanguage = TSLanguage {
        version: 15,
        symbol_count: 3,
        alias_count: 1,
        token_count: 2,
        external_token_count: 0,
        state_count: 3,
        large_state_count: 0,
        production_id_count: 1,
        field_count: 1,
        max_alias_sequence_length: 1,
        production_id_map: PRODUCTION_ID_MAP.as_ptr(),
        parse_table: ptr::null(),
        small_parse_table: SMALL_PARSE_TABLE.as_ptr(),
        small_parse_table_map: SMALL_PARSE_TABLE_MAP.as_ptr(),
        parse_actions: PARSE_ACTIONS.as_ptr(),
        symbol_names: SYMBOL_NAMES.0.as_ptr(),
        field_names: FIELD_NAMES.0.as_ptr(),
        field_map_slices: FIELD_MAP_SLICES.as_ptr(),
        field_map_entries: FIELD_MAP_ENTRIES.as_ptr(),
        symbol_metadata: SYMBOL_METADATA.as_ptr(),
        public_symbol_map: PUBLIC_SYMBOL_MAP.as_ptr(),
        alias_map: ALIAS_MAP.as_ptr(),
        alias_sequences: ALIAS_SEQUENCES.as_ptr(),
        lex_modes: LEX_MODES.as_ptr() as *const _,
        lex_fn: None,
        keyword_lex_fn: None,
        keyword_capture_token: 0,
        external_scanner: ExternalScanner {
            states: ptr::null(),
            symbol_map: ptr::null(),
            create: None,
            destroy: None,
            scan: None,
            serialize: None,
            deserialize: None,
        },
        primary_state_ids: PRIMARY_STATE_IDS.as_ptr(),
        production_lhs_index: PRODUCTION_LHS_INDEX.as_ptr(),
        production_count: 1,
        eof_symbol: 0,
        rules: TS_RULES.as_ptr(),
        rule_count: 1,
    };
}

fn constructed_alias_forest(
    source: &str,
    language: &'static TSLanguage,
) -> (Forest, Grammar, adze_glr_core::ParseTable) {
    let mut parse_table = decode_parse_table(language);
    align_true_glr_parse_table_to_language_symbols(language, &mut parse_table);
    let grammar = parse_table.grammar.clone();
    let start = parse_table.rules[0].lhs;
    let num = parse_table
        .symbol_metadata
        .iter()
        .find(|metadata| metadata.name == "num")
        .map(|metadata| metadata.symbol_id)
        .expect("alias fixture exposes `num`");

    let root = ForestNode {
        id: 0,
        symbol: start,
        span: (0, source.len()),
        alternatives: vec![ForestAlternative { children: vec![1] }],
        error_meta: ErrorMeta::default(),
    };
    let child = ForestNode {
        id: 1,
        symbol: num,
        span: (0, source.len()),
        alternatives: vec![ForestAlternative { children: vec![] }],
        error_meta: ErrorMeta::default(),
    };
    let mut nodes = HashMap::new();
    nodes.insert(0, root.clone());
    nodes.insert(1, child);
    let forest = Forest::from_parse_forest_for_test(ParseForest {
        roots: vec![root],
        nodes,
        grammar: grammar.clone(),
        source: source.to_string(),
        next_node_id: 2,
    });
    (forest, grammar, parse_table)
}

#[test]
fn test_alias_projection_on_streaming_materializer() {
    // Alias sequence entries are columns. The public map [0, 5, 9]
    // makes column 1 a same-name alias and column 2 a visible rename.
    static RENAMED: TSLanguage = TSLanguage {
        alias_sequences: [2u16].as_ptr(),
        ..alias_field_fixture::LANGUAGE
    };
    check_alias_projection(&alias_field_fixture::LANGUAGE, 5, "num");
    check_alias_projection(&RENAMED, 9, "start");
}

fn check_alias_projection(language: &'static TSLanguage, visible: u16, name: &str) {
    let source = "42";
    let (forest, grammar, parse_table) = constructed_alias_forest(source, language);

    let materialize = || {
        materialize_streaming_forest_document(
            source,
            &forest,
            language,
            "alias_field",
            &grammar,
            &parse_table,
        )
        .expect("alias/field forest materializes")
    };

    let document = materialize();
    assert_document_invariants_with_root(&document, source, "alias:42", Some("start"));
    let root = document.tree().root();
    let child = root.child(0).expect("start production exposes one child");
    let identity = child.identity();
    assert!(
        identity.has_alias(),
        "materialized child carries alias metadata"
    );
    assert_eq!(
        identity.alias_symbol_id(),
        Some(identity.visible_id()),
        "the alias symbol drives the visible identity"
    );
    assert_eq!(identity.grammar_id(), adze_ir::SymbolId(5));
    assert_eq!(identity.grammar_name(), Some("num"));
    assert_eq!(identity.visible_id(), adze_ir::SymbolId(visible));
    assert_eq!(identity.visible_name(), Some(name));
    assert_eq!(child.record().alias_symbol_id(), identity.alias_symbol_id());
    assert_eq!(
        root.edge_by_field_name("value")
            .map(|edge| edge.field_name()),
        Some(Some("value")),
        "field identity survives alongside the alias"
    );

    // Repeated materialization is identical (no state carried between runs).
    let first = document_fingerprint(&document);
    for _ in 0..DETERMINISM_RUNS {
        assert_eq!(
            document_fingerprint(&materialize()),
            first,
            "alias/field document materialization is deterministic"
        );
    }

    // `ERROR_SYMBOL` is a distinct identity from every alias fixture symbol.
    assert_ne!(ERROR_SYMBOL, identity.visible_id());

    eprintln!(
        "w4-receipt alias projection children={} visible={:?} grammar={:?} repeats={}",
        root.child_count(),
        identity.visible_id(),
        identity.grammar_id(),
        DETERMINISM_RUNS + 1
    );
}
