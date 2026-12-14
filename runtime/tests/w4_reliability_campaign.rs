//! W4 bounded runtime reliability campaign — deterministic generated route
//! (#1071 → #879).
//!
//! This target is the *executed* companion to the static panic sweep in #1460.
//! It replays the canonical generated entry points (`parse` /
//! `parse_document`) — never the legacy fixed-token GLR fuzz path — over a
//! fixed, in-code seed set and asserts:
//!
//! 1. repeated and permuted executions produce byte-identical structural and
//!    typed projections (determinism, no cross-call leakage);
//! 2. every produced document satisfies the flat-document invariant set
//!    (dense ids, parent/child/edge symmetry, independent point ranges, no
//!    duplicate sibling records, source-bounded diagnostics) in
//!    `support/w4_reliability_harness.rs`;
//! 3. embedded/trailing NUL and UTF-8 boundary seeds retain their original
//!    bytes and report exact offending spans; non-UTF-8 bytes are counted as
//!    unsupported for the `&str` APIs instead of being lossy-converted;
//! 4. field projection exposes the declared field names/ids on the generated
//!    document and typed AST; alias absence is asserted for generated grammars
//!    (alias *presence* is exercised on the streaming materializer in
//!    `w4_reliability_streaming_glr.rs`, because the generated grammar macros
//!    do not currently emit `alias` declarations);
//! 5. nullable and repetition shapes keep exact values, order and spans,
//!    including zero-width hidden aux nodes.
//!
//! Bounded campaign: 30 fixed seeds × 8 repeats plus one permuted pass. No
//! randomness, no unbounded fuzzing, no wall-clock dependence.

#![cfg(all(feature = "pure-rust", feature = "glr", feature = "runtime-e2e"))]

#[path = "support/w4_reliability_harness.rs"]
mod harness;

use adze::document::{AdzeDocument, NodeId, ParseOutcome};
use adze::pure_parser::Parser as PureParser;
use harness::{
    W4_DETERMINISM_RUNS, W4_REPLAY_SEED, W4_TIME_BOUND, assert_document_invariants,
    document_fingerprint, receipt_line, replay_order,
};
use std::time::Instant;

/// One fixed corpus row: which generated grammar, which exact source.
#[derive(Clone, Copy, Debug)]
struct Seed {
    grammar: &'static str,
    source: &'static str,
}

/// Fixed clean seeds. Every entry has an exact typed oracle via
/// [`typed_projection`].
const CLEAN_SEEDS: &[Seed] = &[
    Seed {
        grammar: "det",
        source: "42",
    },
    Seed {
        grammar: "det",
        source: "1 + 2",
    },
    Seed {
        grammar: "det",
        source: "  7  ",
    },
    Seed {
        grammar: "det",
        source: "1\n+\n2",
    },
    Seed {
        grammar: "cnf",
        source: "42",
    },
    Seed {
        grammar: "cnf",
        source: "7 + 2",
    },
    Seed {
        grammar: "cnf",
        source: "7 + 2 * 3",
    },
    Seed {
        grammar: "opt",
        source: "_",
    },
    Seed {
        grammar: "opt",
        source: "1_2.",
    },
    Seed {
        grammar: "opt",
        source: "1_.",
    },
    Seed {
        grammar: "rep2",
        source: "1 2 3",
    },
    Seed {
        grammar: "rep2",
        source: "42",
    },
    Seed {
        grammar: "rep3",
        source: "1,, 2,",
    },
    Seed {
        grammar: "csv",
        source: "alpha, beta",
    },
    Seed {
        grammar: "fielded",
        source: "123+",
    },
    Seed {
        grammar: "mixed",
        source: "((1))",
    },
    Seed {
        grammar: "mixed",
        source: "[1+(2)]",
    },
];

/// Fixed rejected / boundary seeds, including empty, whitespace, NUL,
/// multi-byte and EOF-partial rows.
const REJECTED_SEEDS: &[Seed] = &[
    Seed {
        grammar: "det",
        source: "",
    },
    Seed {
        grammar: "det",
        source: "   ",
    },
    Seed {
        grammar: "det",
        source: "1 +",
    },
    Seed {
        grammar: "det",
        source: "1 ++2",
    },
    Seed {
        grammar: "det",
        source: "1 + @",
    },
    Seed {
        grammar: "det",
        source: "1\x00+2",
    },
    Seed {
        grammar: "det",
        source: "1 + 2\x00",
    },
    Seed {
        grammar: "det",
        source: "é",
    },
    Seed {
        grammar: "det",
        source: "1 + é",
    },
    Seed {
        grammar: "det",
        source: "😀",
    },
    Seed {
        grammar: "det",
        source: "١",
    },
    Seed {
        grammar: "cnf",
        source: "",
    },
    Seed {
        grammar: "cnf",
        source: "7 + @",
    },
    Seed {
        grammar: "cnf",
        source: "7\x00+2",
    },
    Seed {
        grammar: "mixed",
        source: "(",
    },
    Seed {
        grammar: "mixed",
        source: "((((1",
    },
    Seed {
        grammar: "opt",
        source: ".",
    },
    Seed {
        grammar: "opt",
        source: "1__2",
    },
    Seed {
        grammar: "rep3",
        source: ",1,2",
    },
    Seed {
        grammar: "csv",
        source: "",
    },
    Seed {
        grammar: "csv",
        source: "alpha,",
    },
    Seed {
        grammar: "fielded",
        source: "123",
    },
];

fn parse_document(grammar: &str, source: &str) -> AdzeDocument {
    match grammar {
        "det" => adze_example::typed_ast_contract::grammar::parse_document(source),
        "cnf" => adze_example::native_failure_facts_1030::grammar::parse_document(source),
        "opt" => adze_example::optionals::grammar::parse_document(source),
        "rep2" => adze_example::repetitions::grammar2::parse_document(source),
        "rep3" => adze_example::repetitions::grammar3::parse_document(source),
        "rep" => adze_example::repetitions::grammar::parse_document(source),
        "csv" => adze_example::csv_list::grammar::parse_document(source),
        "fielded" => adze_example::fielded_typed_cst_contract::grammar::parse_document(source),
        "mixed" => adze_example::typed_ast_contract::mixed::parse_document(source),
        "single_named" | "single_hash" => {
            adze_example::typed_ast_contract::single::parse_document(source)
        }
        other => panic!("unknown campaign grammar {other}"),
    }
    .unwrap_or_else(|error| panic!("{grammar}:{source:?} retains document facts: {error:?}"))
}

/// Exact typed projection through the documented generated `parse()` entry
/// point. `Ok` carries the `Debug` rendering of the typed value (comparable
/// across runs), `Err` carries the exact diagnostic list.
fn typed_projection(grammar: &str, source: &str) -> String {
    fn render<T: std::fmt::Debug>(result: Result<T, Vec<adze::errors::ParseError>>) -> String {
        match result {
            Ok(value) => format!("Ok({value:?})"),
            Err(errors) => format!(
                "Err({:?})",
                errors
                    .iter()
                    .map(|error| (
                        error.byte_span(),
                        error.reason.to_string(),
                        error.expected.clone()
                    ))
                    .collect::<Vec<_>>()
            ),
        }
    }
    match grammar {
        "det" => render(adze_example::typed_ast_contract::grammar::parse(source)),
        "cnf" => render(adze_example::native_failure_facts_1030::grammar::parse(
            source,
        )),
        "opt" => render(adze_example::optionals::grammar::parse(source)),
        "rep2" => render(adze_example::repetitions::grammar2::parse(source)),
        "rep3" => render(adze_example::repetitions::grammar3::parse(source)),
        "rep" => render(adze_example::repetitions::grammar::parse(source)),
        "csv" => render(adze_example::csv_list::grammar::parse(source)),
        "fielded" => render(adze_example::fielded_typed_cst_contract::grammar::parse(
            source,
        )),
        "mixed" => render(adze_example::typed_ast_contract::mixed::parse(source)),
        other => panic!("unknown campaign grammar {other}"),
    }
}

/// Exact typed projection through `document.ast::<T>()`.
fn document_ast_projection(grammar: &str, document: &AdzeDocument) -> String {
    fn render<T: std::fmt::Debug>(result: Result<T, Vec<adze::errors::ParseError>>) -> String {
        match result {
            Ok(value) => format!("Ok({value:?})"),
            Err(errors) => format!(
                "Err({:?})",
                errors
                    .iter()
                    .map(|error| (error.byte_span(), error.reason.to_string()))
                    .collect::<Vec<_>>()
            ),
        }
    }
    match grammar {
        "det" => render(document.ast::<adze_example::typed_ast_contract::grammar::Expr>()),
        "cnf" => render(document.ast::<adze_example::native_failure_facts_1030::grammar::Expr>()),
        "opt" => render(document.ast::<adze_example::optionals::grammar::Language>()),
        "rep2" => render(document.ast::<adze_example::repetitions::grammar2::NumberList>()),
        "rep3" => render(document.ast::<adze_example::repetitions::grammar3::NumberList>()),
        "rep" => render(document.ast::<adze_example::repetitions::grammar::NumberList>()),
        "csv" => render(document.ast::<adze_example::csv_list::grammar::CsvList>()),
        "fielded" => {
            render(document.ast::<adze_example::fielded_typed_cst_contract::grammar::Pair>())
        }
        "mixed" => render(document.ast::<adze_example::typed_ast_contract::mixed::Expr>()),
        other => panic!("unknown campaign grammar {other}"),
    }
}

fn label(seed: Seed) -> String {
    format!("{}:{:?}", seed.grammar, seed.source)
}

/// One full observation of a seed: document fingerprint, typed `parse()`
/// projection and typed document-AST projection.
fn observe(seed: Seed) -> (String, String, String, usize) {
    let document = parse_document(seed.grammar, seed.source);
    let fingerprint = document_fingerprint(&document);
    let typed = typed_projection(seed.grammar, seed.source);
    let ast = document_ast_projection(seed.grammar, &document);
    (fingerprint, typed, ast, document.tree().node_count())
}

#[test]
fn test_w4_generated_determinism_across_repeated_and_permuted_runs() {
    assert_eq!(W4_REPLAY_SEED, 0x1071_5EED_2026_1215_u64);
    let seeds: Vec<Seed> = CLEAN_SEEDS
        .iter()
        .chain(REJECTED_SEEDS.iter())
        .copied()
        .collect();
    assert_eq!(seeds.len(), 39, "39 fixed seeds retained");
    assert_eq!(
        replay_order(seeds.len()).len(),
        seeds.len(),
        "permutation covers the corpus"
    );

    let started = Instant::now();

    // Baseline: natural order, first observation per seed.
    let baseline: Vec<(String, String, String, usize)> =
        seeds.iter().copied().map(observe).collect();

    // Repeat: the same seeds in LCG-permuted order, W4_DETERMINISM_RUNS times.
    for pass in 0..W4_DETERMINISM_RUNS {
        for index in replay_order(seeds.len()) {
            let seed = seeds[index];
            let (fingerprint, typed, ast, nodes) = observe(seed);
            let (want_fingerprint, want_typed, want_ast, want_nodes) = &baseline[index];
            assert_eq!(
                &fingerprint,
                want_fingerprint,
                "{}: document fingerprint changed on pass {pass}",
                label(seed)
            );
            assert_eq!(
                &typed,
                want_typed,
                "{}: typed parse projection changed on pass {pass}",
                label(seed)
            );
            assert_eq!(
                &ast,
                want_ast,
                "{}: typed document-AST projection changed on pass {pass}",
                label(seed)
            );
            assert_eq!(
                nodes,
                *want_nodes,
                "{}: node count changed on pass {pass}",
                label(seed)
            );
        }
    }

    // Re-run in natural order after the permuted passes: no order sensitivity.
    for (index, seed) in seeds.iter().copied().enumerate() {
        let (fingerprint, typed, ast, _) = observe(seed);
        assert_eq!(
            fingerprint,
            baseline[index].0,
            "{}: natural-order replay after permutations",
            label(seed)
        );
        assert_eq!(typed, baseline[index].1, "{}: typed replay", label(seed));
        assert_eq!(ast, baseline[index].2, "{}: AST replay", label(seed));
    }

    let elapsed = started.elapsed();
    assert!(
        elapsed < W4_TIME_BOUND,
        "bounded determinism campaign took {elapsed:?} (bound {W4_TIME_BOUND:?})"
    );

    // Non-vacuous accounting: both classes really executed.
    let clean_parsed = CLEAN_SEEDS
        .iter()
        .filter(|seed| typed_projection(seed.grammar, seed.source).starts_with("Ok("))
        .count();
    let rejected = REJECTED_SEEDS
        .iter()
        .filter(|seed| !typed_projection(seed.grammar, seed.source).starts_with("Ok("))
        .count();
    assert_eq!(
        clean_parsed,
        CLEAN_SEEDS.len(),
        "all clean seeds typed-parse"
    );
    assert_eq!(rejected, REJECTED_SEEDS.len(), "all rejected seeds reject");
    eprintln!(
        "w4-receipt determinism seeds={} clean={} rejected={} repeats={} elapsed={elapsed:?}",
        seeds.len(),
        clean_parsed,
        rejected,
        W4_DETERMINISM_RUNS + 1
    );
}

#[test]
fn test_w4_flat_document_invariants_across_input_classes() {
    let started = Instant::now();
    let mut totals = harness::DocumentStats::default();
    let mut complete = 0usize;
    let mut recovered = 0usize;
    let mut failed = 0usize;
    let mut seeds_with_fielded_edges = 0usize;

    for seed in CLEAN_SEEDS.iter().chain(REJECTED_SEEDS.iter()).copied() {
        let document = parse_document(seed.grammar, seed.source);
        let stats = assert_document_invariants(&document, seed.source, &label(seed));
        receipt_line(&label(seed), stats);
        totals.nodes += stats.nodes;
        totals.edges += stats.edges;
        totals.diagnostics += stats.diagnostics;
        totals.zero_width += stats.zero_width;
        totals.fielded_edges += stats.fielded_edges;
        totals.extras += stats.extras;
        totals.errors += stats.errors;
        totals.missing += stats.missing;
        if stats.fielded_edges > 0 {
            seeds_with_fielded_edges += 1;
        }
        match document.outcome() {
            ParseOutcome::Complete => complete += 1,
            ParseOutcome::Recovered => recovered += 1,
            ParseOutcome::Failed => failed += 1,
        }
    }

    let elapsed = started.elapsed();
    assert!(
        elapsed < W4_TIME_BOUND,
        "flat-document walk took {elapsed:?}"
    );
    assert!(totals.nodes > 100, "nonzero node walk: {totals:?}");
    assert!(totals.edges > 100, "nonzero edge walk: {totals:?}");
    assert!(totals.diagnostics > 0, "rejected seeds carry diagnostics");
    assert!(seeds_with_fielded_edges > 0, "fielded documents executed");
    assert_eq!(complete, CLEAN_SEEDS.len(), "clean seeds are Complete");
    assert_eq!(
        complete + recovered + failed,
        CLEAN_SEEDS.len() + REJECTED_SEEDS.len(),
        "every seed produced one outcome"
    );

    // W4-2 (reported, unpatched): one Complete nullable-repetition document is
    // rejected by the production required-child validator. Exactly this known
    // seed may fail; any additional failure is a new finding and fails here.
    let mut children_rejections: Vec<String> = Vec::new();
    for seed in CLEAN_SEEDS.iter().chain(REJECTED_SEEDS.iter()).copied() {
        let document = parse_document(seed.grammar, seed.source);
        if document.outcome() == ParseOutcome::Complete && document.validate_children().is_err() {
            children_rejections.push(label(seed));
        }
    }
    assert_eq!(
        children_rejections,
        vec!["rep3:\"1,, 2,\"".to_string()],
        "only the documented nullable-repetition required-child defect (W4-2) fails"
    );

    eprintln!(
        "w4-receipt flat-document seeds={} complete={complete} recovered={recovered} failed={failed} nodes={} edges={} diagnostics={} zero_width={} fielded_edges={} extras={} children_rejections={children_rejections:?} elapsed={elapsed:?}",
        CLEAN_SEEDS.len() + REJECTED_SEEDS.len(),
        totals.nodes,
        totals.edges,
        totals.diagnostics,
        totals.zero_width,
        totals.fielded_edges,
        totals.extras,
    );
}

/// Exact NUL / UTF-8 boundary facts. Embedded and trailing NUL are source data
/// (never an EOF sentinel) and multi-byte scalars keep their exact byte spans.
#[test]
fn test_w4_nul_and_utf8_boundaries_are_exact() {
    type Fact<'a> = (
        &'a str,
        &'a str,
        ParseOutcome,
        &'a [(usize, usize, &'a str)],
    );
    let facts: &[Fact<'_>] = &[
        ("det", "1\x00+2", ParseOutcome::Recovered, &[(1, 2, "\0")]),
        ("det", "1 + 2\x00", ParseOutcome::Recovered, &[(5, 6, "\0")]),
        (
            "det",
            "é",
            ParseOutcome::Failed,
            &[(0, 2, "é"), (2, 2, "end of input")],
        ),
        (
            "det",
            "1 + é",
            ParseOutcome::Failed,
            &[(4, 6, "é"), (6, 6, "end of input")],
        ),
        (
            "det",
            "😀",
            ParseOutcome::Failed,
            &[(0, 4, "😀"), (4, 4, "end of input")],
        ),
        (
            "det",
            "١",
            ParseOutcome::Failed,
            &[(0, 2, "١"), (2, 2, "end of input")],
        ),
        ("cnf", "\x00", ParseOutcome::Failed, &[(0, 1, "\0")]),
        ("cnf", "7 + é", ParseOutcome::Failed, &[(4, 6, "é")]),
    ];

    for &(grammar, source, want_outcome, want_diagnostics) in facts {
        let document = parse_document(grammar, source);
        assert_eq!(
            document.source_text(),
            source,
            "{grammar}:{source:?}: text identity"
        );
        assert_eq!(
            document.source_bytes(),
            source.as_bytes(),
            "{grammar}:{source:?}: byte identity (no lossy conversion)"
        );
        assert_eq!(
            document.outcome(),
            want_outcome,
            "{grammar}:{source:?}: exact outcome"
        );
        let got: Vec<(usize, usize, String)> = document
            .diagnostics()
            .iter()
            .map(|diagnostic| {
                let span = diagnostic.byte_span();
                (
                    span.start,
                    span.end,
                    diagnostic
                        .found
                        .clone()
                        .unwrap_or_else(|| "<none>".to_string()),
                )
            })
            .collect();
        let want: Vec<(usize, usize, String)> = want_diagnostics
            .iter()
            .map(|&(start, end, found)| (start, end, found.to_string()))
            .collect();
        assert_eq!(got, want, "{grammar}:{source:?}: exact diagnostic facts");
        assert_document_invariants(&document, source, &format!("{grammar}:{source:?}"));
        // Every node/diagnostic span already proved char-boundary aligned by
        // the harness; the exact offending slices must reproduce the source.
        for &(start, end, _) in want_diagnostics {
            assert_eq!(
                document.source_slice(start..end),
                source.get(start..end),
                "{grammar}:{source:?}: offending slice {start}..{end}"
            );
        }
    }

    // UTF-8 boundary behaviour of the documented source accessor.
    let document = parse_document("det", "1 + é");
    assert_eq!(document.source_slice(3..4), Some(" "));
    assert_eq!(document.source_slice(4..5), None, "mid-scalar byte offset");
    assert_eq!(document.source_slice(4..6), Some("é"));
    assert_eq!(document.source_slice(0..99), None, "out-of-bounds range");

    // Byte-oriented rejection of non-UTF-8 belongs to the byte entry point, not
    // to the `&str` APIs. Count it explicitly; never substitute replacement
    // characters and claim coverage.
    let invalid: Vec<u8> = b"1 + "
        .iter()
        .copied()
        .chain(std::iter::once(0xff))
        .collect();
    let mut unsupported = 0usize;
    match std::str::from_utf8(&invalid) {
        Ok(text) => panic!("invalid bytes decoded losslessly?! {text:?}"),
        Err(_) => unsupported += 1,
    }
    assert_eq!(unsupported, 1, "one unsupported-bytes seed counted");
    let byte_route_language = adze_example::typed_ast_contract::grammar::language();
    let mut byte_parser = PureParser::new();
    byte_parser
        .set_language(byte_route_language)
        .expect("byte route language");
    let byte_result = byte_parser.parse_bytes(&invalid);
    assert!(
        byte_result.root.is_none(),
        "invalid UTF-8 bytes do not produce a tree: {:?}",
        byte_result.root
    );
    assert!(
        !byte_result.errors.is_empty(),
        "invalid UTF-8 bytes produce structured errors, not a panic"
    );
    assert!(
        byte_result
            .errors
            .iter()
            .all(|error| error.position <= invalid.len()),
        "byte-route error positions are source-bounded"
    );
    // The original bytes are retained in identity; nothing was rewritten.
    assert_eq!(invalid, b"1 + \xff");
    eprintln!(
        "w4-receipt nul-utf8 facts={} unsupported_bytes={unsupported} byte_route_errors={}",
        facts.len(),
        byte_result.errors.len()
    );
}

#[test]
fn test_w4_field_projection_cases() {
    // `fielded_typed_cst_contract`: Pair { left: i32, right: () }.
    let source = "123+";
    let document = parse_document("fielded", source);
    assert_document_invariants(&document, source, "fielded:123+");
    let root = document.tree().root();
    let pair = root.child(0).expect("source_file wraps the Pair node");
    assert_eq!(pair.kind_name(), Some("Pair"));
    assert_eq!(pair.byte_range(), 0..4);
    assert_eq!(pair.child_count(), 2, "Pair has left and right children");
    assert_eq!(pair.field_name_for_child(0), Some("left"));
    assert_eq!(pair.field_name_for_child(1), Some("right"));
    let left = pair.child(0).expect("left child");
    let right = pair.child(1).expect("right child");
    assert_eq!(left.byte_range(), 0..3);
    assert_eq!(right.byte_range(), 3..4);
    assert_eq!(
        pair.child_by_field_name("left")
            .map(|node| node.byte_range()),
        Some(0..3)
    );
    assert_eq!(
        pair.child_by_field_name("right")
            .map(|node| node.byte_range()),
        Some(3..4)
    );
    assert!(pair.child_by_field_name("missing").is_none());
    assert!(
        root.edge_by_field_name("left").is_none(),
        "fields belong to the Pair node, not the source_file root"
    );
    let left_edge = pair
        .edge_by_field_name("left")
        .expect("left field edge exists");
    assert_eq!(
        left_edge.child().map(|node| node.node_id()),
        Some(left.node_id())
    );
    assert_eq!(left_edge.field_name(), Some("left"));

    // Field metadata round-trips through the language projection.
    let language = document.language();
    assert_eq!(
        language.field_count(),
        2,
        "Pair declares exactly two fields"
    );
    for name in ["left", "right"] {
        let field_id = language
            .field_id_for_name(name)
            .unwrap_or_else(|| panic!("{name} declared"));
        assert_eq!(language.field_name_for_id(field_id.get()), Some(name));
        // Every field id on a real edge resolves back to the declared name.
        let child = pair.child_by_field_name(name).expect("fielded child");
        assert_eq!(child.field_name(), Some(name));
        assert_eq!(child.field_id(), Some(field_id));
    }

    assert_eq!(
        typed_projection("fielded", source),
        "Ok(Pair { left: 123, right: () })"
    );
    assert_eq!(
        document_ast_projection("fielded", &document),
        "Ok(Pair { left: 123, right: () })",
        "parse() and parse_document().ast() agree"
    );
    assert_eq!(
        document.outcome(),
        ParseOutcome::Complete,
        "fielded seed is clean"
    );

    // `single::Named` projects a renamed sole field ("body").
    let source = "n";
    let document = parse_document("single_named", source);
    assert_document_invariants(&document, source, "single:n");
    let body = document
        .tree()
        .root()
        .child(0)
        .and_then(|atom| atom.child(0))
        .and_then(|named| named.child(0))
        .expect("Atom -> Atom_Named -> leaf");
    assert_eq!(body.field_name(), Some("body"));
    assert_eq!(body.utf8_text().expect("leaf text"), "n");
    assert_eq!(
        body.parent()
            .and_then(|parent| parent.child_by_field_name("body"))
            .map(|node| node.node_id()),
        Some(body.node_id())
    );
    assert_eq!(
        adze_example::typed_ast_contract::single::parse("n").unwrap(),
        adze_example::typed_ast_contract::single::Atom::Named {
            label: "n".into(),
            tag: 5,
        }
    );

    // Field projection survives a conversion failure without inventing a value.
    let document = parse_document("single_hash", "#");
    let errors = document
        .ast::<adze_example::typed_ast_contract::single::Atom>()
        .expect_err("'#' converts through parse::<u8>() and fails");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].byte_span(), 0..1);
    assert!(matches!(
        errors[0].reason,
        adze::errors::ParseErrorReason::ConversionFailed(_)
    ));
    assert_document_invariants(&document, "#", "single:#");

    // Generated grammars currently declare no aliases: the visible identity is
    // the grammar identity everywhere. Alias *presence* is covered on the
    // streaming materializer target.
    let aliased = CLEAN_SEEDS
        .iter()
        .map(|seed| {
            let document = parse_document(seed.grammar, seed.source);
            let tree = document.tree();
            (0..tree.node_count())
                .filter(|&raw| tree.node(NodeId::new(raw)).unwrap().identity().has_alias())
                .count()
        })
        .sum::<usize>();
    assert_eq!(
        aliased, 0,
        "no generated campaign grammar declares aliases; absence is asserted, not assumed"
    );
    eprintln!(
        "w4-receipt fields pair_fields={} left={:?} right={:?} aliased_nodes={aliased}",
        language.field_count(),
        left.byte_range(),
        right.byte_range()
    );
}

#[test]
fn test_w4_nullable_and_repetition_cases() {
    use adze_example::optionals::grammar as opt;
    use adze_example::repetitions::{grammar as rep, grammar3 as rep3};

    // Nullable fields: every present/absent combination keeps its exact value
    // and the absent span where the optional would have started.
    type OptCase = (
        &'static str,
        Option<i32>,
        Option<i32>,
        (usize, usize),
        Option<()>,
    );
    let cases: &[OptCase] = &[
        ("_", None, None, (1, 1), None),
        ("_.", None, None, (1, 1), Some(())),
        ("1_", Some(1), None, (2, 2), None),
        ("1_.", Some(1), None, (2, 2), Some(())),
        ("1_2", Some(1), Some(2), (2, 3), None),
        ("1_2.", Some(1), Some(2), (2, 3), Some(())),
        ("_2", None, Some(2), (1, 2), None),
        ("_2.", None, Some(2), (1, 2), Some(())),
        ("42_7.", Some(42), Some(7), (3, 4), Some(())),
    ];
    for &(source, want_v, want_t, want_span, want_d) in cases {
        let parsed = opt::parse(source).unwrap_or_else(|errors| panic!("{source:?}: {errors:?}"));
        assert_eq!(parsed.v, want_v, "{source:?}: leading optional");
        assert_eq!(
            parsed.t.value.as_ref().map(|number| number.v),
            want_t,
            "{source:?}: nested optional"
        );
        assert_eq!(parsed.t.span, want_span, "{source:?}: nested optional span");
        assert_eq!(parsed._d, want_d, "{source:?}: trailing optional");
        let document = parse_document("opt", source);
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert_document_invariants(
            &document,
            source,
            &label(Seed {
                grammar: "opt",
                source,
            }),
        );
        let via_document: opt::Language = document.ast().expect("document AST");
        assert_eq!(via_document.v, want_v, "{source:?}: document AST");
        assert_eq!(via_document.t.span, want_span, "{source:?}: document span");
    }

    // Nullable repeated elements (trailing/gap `None`s) keep order and spans.
    let nullable = rep3::parse("1,, 2,").expect("nullable elements parse");
    let values: Vec<(Option<i32>, (usize, usize))> = nullable
        .numbers
        .value
        .iter()
        .map(|item| (item.value, item.span))
        .collect();
    assert_eq!(
        values,
        vec![
            (Some(1), (0, 1)),
            (None, (2, 2)),
            (Some(2), (4, 5)),
            (None, (6, 6)),
        ],
        "exact nullable element values and spans"
    );
    assert_eq!(nullable.metadata, 123, "declared skip metadata preserved");
    let document = parse_document("rep3", "1,, 2,");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_document_invariants(&document, "1,, 2,", "rep3:nullable");
    let zero_width: Vec<String> = (0..document.tree().node_count())
        .filter_map(|raw| document.tree().node(NodeId::new(raw)))
        .filter(|node| node.byte_range().is_empty())
        .map(|node| {
            assert!(
                !node.is_visible(),
                "zero-width nullable node {:?} is hidden aux",
                node.node_id()
            );
            node.kind_name().unwrap_or("<none>").to_string()
        })
        .collect();
    assert!(
        zero_width
            .iter()
            .all(|kind| kind.starts_with("_repeat_aux") || kind.starts_with("_choice_aux")),
        "zero-width nullable nodes are declared aux nodes: {zero_width:?}"
    );

    // Zero-or-more accepts the empty source; one-or-more rejects it.
    let empty_document = parse_document("rep3", "");
    assert_eq!(empty_document.outcome(), ParseOutcome::Complete);
    let empty = rep3::parse("").expect("zero-or-more accepts empty");
    assert!(empty.numbers.value.is_empty());
    assert_eq!(empty.numbers.span, (0, 0));
    assert_ne!(
        parse_document("rep", "").outcome(),
        ParseOutcome::Complete,
        "non_empty repetition rejects the empty source"
    );
    assert!(
        rep::parse("").is_err(),
        "non_empty repetition rejects the empty source"
    );

    // Delimited repetition: exact values, order and spans.
    let csv = adze_example::csv_list::grammar::parse("alpha, beta").expect("csv list");
    let items: Vec<(&str, (usize, usize))> = csv
        .items
        .value
        .iter()
        .map(|item| (item.value.as_str(), item.span))
        .collect();
    assert_eq!(
        items,
        vec![("alpha", (0, 5)), ("beta", (7, 11))],
        "exact delimited repetition"
    );
    assert_eq!(csv.items.span, (0, 11));

    // Bounded bulk repetition: no duplicate spans, no unbounded time.
    let bulk_items: Vec<String> = (0..64).map(|value| value.to_string()).collect();
    let bulk_source = bulk_items.join(", ");
    let started = Instant::now();
    let bulk_document = parse_document("rep", &bulk_source);
    let bulk = rep::parse(&bulk_source).expect("64 delimited items parse");
    let elapsed = started.elapsed();
    assert!(
        elapsed < W4_TIME_BOUND,
        "64-item repetition took {elapsed:?}"
    );
    assert_eq!(bulk_document.outcome(), ParseOutcome::Complete);
    assert_eq!(bulk.numbers.value.len(), 64, "all bulk items retained");
    assert_eq!(
        bulk.numbers.value[63].value, 63,
        "bulk order preserved to the last item"
    );
    let stats = assert_document_invariants(&bulk_document, &bulk_source, "rep:bulk-64");
    assert!(
        stats.nodes > 2 * 64,
        "bulk document walked {} nodes",
        stats.nodes
    );
    assert_eq!(
        stats.zero_width, 1,
        "one zero-width repeat-aux node for a 64-item repetition"
    );

    eprintln!(
        "w4-receipt nullable-optional cases={} nullable_elements={} csv_items={} bulk_items={} bulk_nodes={} bulk_elapsed={elapsed:?}",
        cases.len(),
        values.len(),
        items.len(),
        bulk.numbers.value.len(),
        stats.nodes,
    );
}

/// DEFECT W4-2 (reported, unpatched): a `Complete` nullable-repetition document
/// is rejected by the production required-child validator.
///
/// Minimized reproducer (5 bytes):
///
/// ```text
/// cargo test -p adze --features "pure-rust,glr,runtime-e2e" \
///   --test w4_reliability_campaign \
///   w4_defect_nullable_repetition_document_fails_required_child_validation \
///   -- --exact --ignored --nocapture
/// ```
///
/// Observed raw failure text:
///
/// ```text
/// assertion `left == right` failed: Complete nullable-repetition document
///   left: Err(MissingRequiredChild { parent: NodeId(9), owner: SymbolId(2) })
///  right: Ok(())
/// ```
///
/// Scope facts collected by this campaign:
/// * `repetitions::grammar3` (a delimited `Spanned<Vec<Spanned<Option<i32>>>>`)
///   parses `"1, 2"` with exact typed values `[(Some(1),0..1),(Some(2),3..4)]`
///   and outcome `Complete`, yet `AdzeDocument::validate_children()` returns
///   `MissingRequiredChild { owner: SymbolId(2) }`;
/// * `"1,, 2,"` shows the same at `NodeId(14)`;
/// * single-element `"1"`/`"1,"`, the non-nullable `repetitions::grammar`,
///   `optionals`, `csv_list`, `fielded_typed_cst_contract` and every other
///   campaign seed return `Ok(())`;
/// * two public contract surfaces therefore disagree for the same document:
///   `outcome() == Complete` (and typed extraction succeeds) versus the
///   required-child validator rejecting it.
///
/// The selected tree hides the nullable element under an unnamed aux node, so
/// the visible parent carries no named child although the transported child
/// schema marks one required. This is a schema/validator projection gap (owner:
/// document child-schema projection, cf. #1187), not tree corruption: ranges,
/// parent/child/edge symmetry and typed values all hold. Not patched here
/// because `runtime/src` belongs to other lanes.
#[test]
#[ignore = "genuine unpatched defect: Complete nullable-repetition document fails validate_children (W4-2)"]
fn w4_defect_nullable_repetition_document_fails_required_child_validation() {
    use adze_example::repetitions::grammar3;

    let document = grammar3::parse_document("1, 2").expect("document facts");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_eq!(
        document.validate_children(),
        Ok(()),
        "a Complete document must satisfy its declared required children"
    );
}
