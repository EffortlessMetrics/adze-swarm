//! Bounded typed projection and native refusal on the actual streaming route.
#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::__private::{EngineDispatch, engine_dispatch_for_language};
use adze::document::ParseOutcome;
use adze::errors::{ParseError, ParseErrorReason};
use adze::extract_budget::TYPED_EXTRACTION_DEPTH_LIMIT;
use adze_example::dangling_else::grammar::{self, Expr, Statement};

const PREFIX: &str = "if a then ";

fn check_depth(depth: usize) {
    let input = format!("{}other", PREFIX.repeat(depth));
    let doc = grammar::parse_document(&input).unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert!(doc.diagnostics().is_empty());
    let root = doc.tree().root();
    assert_eq!(root.kind_name(), Some("source_file"));
    assert_eq!(root.byte_range(), 0..input.len());
    // Each nested statement adds an IfThen, two keywords, an expression
    // and its identifier. The innermost Other and document add three nodes.
    assert_eq!(doc.tree().node_count(), 5 * depth + 3);
    assert_eq!(doc.tree().edge_count(), 5 * depth + 2);
    let check = |value: Result<Statement, Vec<ParseError>>| {
        if depth > TYPED_EXTRACTION_DEPTH_LIMIT {
            let errors = value.unwrap_err();
            let [refusal] = errors.as_slice() else {
                panic!("expected one refusal: {errors:?}")
            };
            assert!(matches!(
                refusal.reason,
                ParseErrorReason::RecursionLimit {
                    depth: 1025,
                    limit: 1024
                }
            ));
            // The expression on the 1025th 'if' comes before its statement.
            let byte = PREFIX.len() * TYPED_EXTRACTION_DEPTH_LIMIT + "if ".len();
            assert_eq!(refusal.byte_span(), byte..byte);
            assert!(refusal.expected.is_empty());
            return;
        }
        let value = value.unwrap();
        let mut node = &value;
        for _ in 0..depth {
            let Statement::IfThen((), expr, (), next) = node else {
                panic!("expected if")
            };
            assert!(matches!(expr.as_ref(), Expr::Var(name) if name == "a"));
            node = next;
        }
        assert!(matches!(node, Statement::Other(())));
    };
    check(grammar::parse(&input));
    check(doc.ast::<Statement>());
    check(
        doc.ast_from_node::<Statement>(root.node_id())
            .map(|v| v.into_value()),
    );
    // Projection refusal is local. Cloning, reading and dropping syntax
    // remain safe even after all three typed calls refused the value.
    let cloned = doc.clone();
    drop(doc);
    assert_eq!(cloned.outcome(), ParseOutcome::Complete);
    assert_eq!(cloned.source_text(), input);
    assert!(cloned.diagnostics().is_empty());
}

#[test]
fn test_generated_streaming_typed_boundary() {
    assert_eq!(TYPED_EXTRACTION_DEPTH_LIMIT, 1024);
    assert_eq!(
        engine_dispatch_for_language(grammar::language()),
        EngineDispatch::StreamingGlr
    );
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            for depth in [1, 64, 256, 1024, 1025, 2048, 1024] {
                check_depth(depth);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn test_deep_syntax_failure_precedes_typed_extraction() {
    let clean = format!("{}other", PREFIX.repeat(1024));
    for tail in ["\0", "λ", "🦀"] {
        let input = format!("{clean}{tail}");
        let errors = grammar::parse(&input).unwrap_err();
        let document = grammar::parse_document(&input).unwrap();
        assert_ne!(document.outcome(), ParseOutcome::Complete);
        assert_eq!(document.diagnostics().len(), 1);
        let span = clean.len()..input.len();
        assert_eq!(document.diagnostics()[0].byte_span(), span);
        assert_eq!(document.diagnostics()[0].found.as_deref(), Some(tail));
        for result in [
            errors,
            document.ast::<Statement>().unwrap_err(),
            document
                .ast_from_node::<Statement>(document.tree().root().node_id())
                .unwrap_err(),
        ] {
            assert_eq!(result.len(), 1);
            assert!(matches!(
                &result[0].reason,
                ParseErrorReason::UnexpectedToken(_)
            ));
            assert_eq!(result[0].byte_span(), span);
        }
    }
    check_depth(1);
}

#[test]
fn test_streaming_refusal_never_runs_a_successful_lr_converter() {
    use adze::Extract;
    use adze_example::native_failure_facts_1030::{
        NATIVE_FAILURE_FACTS_1030_CALLS as CALLS, grammar as counted,
    };
    use std::sync::atomic::Ordering::SeqCst;
    // The only test in this binary that uses this instrumented grammar.
    // First demonstrate that the unselected LR engine really does accept.
    // Stay below the extraction depth limit for the right-nested LR tree.
    let source = ["1"; 200].join("+");
    let mut lr = adze::pure_parser::Parser::new();
    lr.set_language(counted::language()).unwrap();
    let result = lr.parse_string(&source);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let root = result.root.unwrap();
    CALLS.store(0, SeqCst);
    let accepted = counted::Expr::try_extract(Some(&root), source.as_bytes(), 0, None).unwrap();
    let mut node = &accepted;
    for _ in 1..200 {
        let counted::Expr::Binary(left, op, right) = node else {
            panic!("expected addition")
        };
        assert_eq!(**left, counted::Expr::Number(1));
        assert_eq!(op, "+");
        node = right;
    }
    assert_eq!(node, &counted::Expr::Number(1));
    assert_eq!(CALLS.load(SeqCst), 200);

    // The generated typed and document entry points must each refuse.
    // An LR diagnostic retry or conversion would increment the counter.
    assert_eq!(
        engine_dispatch_for_language(counted::language()),
        EngineDispatch::StreamingGlr
    );
    for (source, byte, row, column) in [
        (source.clone(), 369, 0, 369),
        (source.replacen('+', "+\r\n", 1), 371, 1, 367),
    ] {
        CALLS.store(0, SeqCst);
        let errors = counted::parse(&source).unwrap_err();
        assert_eq!(CALLS.load(SeqCst), 0);
        let doc = counted::parse_document(&source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Failed);
        let [failure] = doc.diagnostics() else {
            panic!("one native diagnostic required")
        };
        assert_eq!(failure.found, None);
        assert!(failure.expected.is_empty());
        assert_eq!(failure.byte_span(), byte..byte);
        assert_eq!(failure.point_range.start, failure.point_range.end);
        assert_eq!(failure.point_range.start.row, row);
        assert_eq!(failure.point_range.start.column, column);
        let rendered = format!(
            "GLR active stack limit (1048576) exceeded at {}:{} (bytes {byte}..{byte})",
            row + 1,
            column + 1
        );
        assert_eq!(failure.to_string(), rendered);
        let excerpt = failure.display_with_source(&source).to_string();
        assert_eq!(excerpt.lines().next(), Some(rendered.as_str()));
        assert_eq!(excerpt.matches("bytes ").count(), 1);
        assert_eq!(
            failure.message,
            format!("GLR active stack limit (1048576) exceeded at bytes {byte}..{byte}")
        );
        let mut custom = failure.clone();
        custom.message.push_str(" in a user note");
        assert_eq!(
            custom.to_string(),
            format!(
                "{} at {}:{} (bytes {byte}..{byte})",
                custom.message,
                row + 1,
                column + 1
            )
        );
        #[cfg(feature = "serialization")]
        {
            let json = doc.to_json_value();
            let point = serde_json::json!({"row":row, "column":column});
            assert_eq!(
                json["diagnostics"],
                serde_json::json!([{
                    "start_byte":byte, "end_byte":byte,
                    "point_range":{"start":point, "end":point},
                    "found":null, "expected":[], "message":failure.message,
                    "related_nodes":[1]
                }])
            );
        }
        for result in [
            errors,
            doc.ast::<counted::Expr>().unwrap_err(),
            doc.clone()
                .ast_from_node::<counted::Expr>(doc.tree().root().node_id())
                .unwrap_err(),
        ] {
            assert_eq!(result.len(), 1);
            assert!(matches!(
                result[0].reason,
                ParseErrorReason::GlrStackLimit { limit: 1_048_576 }
            ));
            assert_eq!(result[0].byte_span(), failure.byte_span());
            assert_eq!(result[0].display_with_source(&source).to_string(), excerpt);
            assert_eq!(result[0].to_string(), failure.message);
            assert!(result[0].expected.is_empty());
        }
        assert_eq!(CALLS.load(SeqCst), 0);
        assert_eq!(counted::parse("7").unwrap(), counted::Expr::Number(7));
        assert_eq!(CALLS.load(SeqCst), 1);
    }
}
