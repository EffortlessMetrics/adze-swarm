//! Exercise the saved Python failures through each generated public view.
use super::{
    EngineDispatch, ParseError, ParseOutcome, engine_dispatch_for_language, get_language, parse,
    py, selected,
};
use adze::document::DocumentPoint;
use adze::errors::ParseErrorReason;

const BROKEN: &str = include_str!("../../../../golden-tests/python/fixtures/syntax_error.py");

#[test]
fn syntax_fixture_and_edits_keep_the_first_literal_and_byte_range() {
    for (source, found, span) in [
        (BROKEN.to_owned(), "=", 17..18),
        (BROKEN.replace('x', "π"), "=", 18..19),
        (BROKEN.replace('y', "π"), "=", 18..19),
        (BROKEN.replace("= 2", "\0 2"), "\0", 17..18),
        (BROKEN.replace("= 2", "😀 2"), "😀", 17..21),
        (format!("{BROKEN}pass\n"), "=", 17..18),
    ] {
        assert_eq!(&source[span.clone()], found);
        let syntax = selected(|| parse(&source)).expect_err(&source);
        let error = syntax.downcast_ref::<ParseError>().unwrap();
        assert_eq!(error.byte_span(), span);
        assert_eq!(error.expected, [")", ","]);
        assert!(
            matches!(&error.reason, ParseErrorReason::UnexpectedToken(token)
            if token == &format!("{found}; expected one of: ), ,"))
        );

        let document = selected(|| py::parse_document(&source)).unwrap();
        // Only the LR route keeps the assignments around the broken header.
        let outcome = match engine_dispatch_for_language(get_language()) {
            EngineDispatch::DeterministicLr => ParseOutcome::Recovered,
            _ => ParseOutcome::Failed,
        };
        assert_eq!(document.outcome(), outcome);
        assert_eq!(document.source_bytes(), source.as_bytes());
        let first = &document.diagnostics()[0];
        assert_eq!(first.byte_span(), span);
        let column = if source.contains("\nπ ") { 3 } else { 2 };
        assert_eq!(first.point_range.start, DocumentPoint { row: 2, column });
        assert_eq!(
            first.point_range.end,
            DocumentPoint {
                row: 2,
                column: column + u32::try_from(found.len()).unwrap(),
            }
        );
        assert_eq!(first.found.as_deref(), Some(found));
        assert_eq!(first.expected, error.expected);
        if engine_dispatch_for_language(get_language()) == EngineDispatch::DeterministicLr {
            assert_eq!(first.message, format!("{found}; expected one of: ), ,"));
        } else {
            assert_eq!(first.message, error.to_string());
        }
        let summary = format!(r#"unexpected token {found:?}, expected one of: ")", ",""#);
        for display in [
            error.to_string(),
            error.display_with_source(&source).to_string(),
            first.to_string(),
            first.display_with_source(&source).to_string(),
        ] {
            assert!(display.starts_with(&format!("{summary} at ")), "{display}");
            assert_eq!(display.matches("expected one of:").count(), 1, "{display}");
        }
        for errors in [
            selected(|| py::parse(&source)).err().unwrap(),
            document.ast::<py::Module>().err().unwrap(),
        ] {
            assert_eq!(errors[0].byte_span(), span);
            assert_eq!(errors[0].expected, error.expected);
            assert_eq!(errors[0].to_string(), error.to_string());
        }
    }
}

fn assignment(line: &py::SimpleStatement, name: &str, value: &str) {
    let py::SimpleStmt::Assignment(a) = &line.statement else {
        panic!("expected assignment to {name}");
    };
    let py::Expression::Primary(py::PrimaryExpression::Identifier(target)) = &a.target else {
        panic!("expected identifier {name}");
    };
    let py::Expression::Primary(py::PrimaryExpression::Literal(py::Literal::Number(number))) =
        &a.value
    else {
        panic!("expected numeric literal {value}");
    };
    assert_eq!(target.name, name);
    assert_eq!(number.value, value);
}

#[test]
fn repairing_the_header_recovers_both_assignments_and_the_function() {
    let repaired = BROKEN.replace("foo(", "foo(): pass");
    let root = selected(|| parse(&repaired)).unwrap();
    assert_eq!(root.start_byte()..root.end_byte(), 0..28);
    assert!(!root.has_error());
    let document = selected(|| py::parse_document(&repaired)).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(document.diagnostics().is_empty());
    for module in [
        selected(|| py::parse(&repaired)).unwrap(),
        document.ast::<py::Module>().unwrap(),
    ] {
        let [
            py::Statement::Simple(first),
            py::Statement::Compound(py::CompoundStatement::Function(function)),
            py::Statement::Simple(last),
        ] = module.statements.as_slice()
        else {
            panic!("expected assignment, function, assignment");
        };
        assignment(first, "x", "1");
        assignment(last, "y", "2");
        assert_eq!(function.name.name, "foo");
        assert!(function.parameters.params.is_empty());
        let py::Suite::Inline(suite) = &function.body else {
            panic!("expected inline suite");
        };
        assert!(matches!(
            suite.statements.as_slice(),
            [py::SimpleStmt::Pass(_)]
        ));
    }
}

#[test]
fn long_expression_never_returns_a_complete_prefix_or_typed_value() {
    let source = include_str!("../../../../golden-tests/python/fixtures/long_expression.py");
    let syntax = selected(|| parse(source)).unwrap_err();
    let error = syntax.downcast_ref::<ParseError>().unwrap();
    let document = selected(|| py::parse_document(source)).unwrap();
    assert_eq!(document.source_bytes(), source.as_bytes());
    // The grammar still lacks comprehensions. Streaming also exhausts its
    // active stacks on the preceding chain. Keep those two facts distinct.
    if engine_dispatch_for_language(get_language()) == EngineDispatch::StreamingGlr {
        assert_eq!(document.outcome(), ParseOutcome::Failed);
        // Reductions run at the pending token, so the refusal is located at
        // the `+` that follows the skipped space.
        assert_eq!(&source[33..35], " +");
        assert_eq!(error.byte_span(), 34..34);
        assert_eq!(
            error.to_string(),
            "GLR active stack limit (1024) exceeded at bytes 34..34"
        );
        #[cfg(feature = "glr")]
        assert!(matches!(
            error.reason,
            ParseErrorReason::GlrStackLimit { limit: 1024 }
        ));
        assert!(error.expected.is_empty());
    } else {
        assert_eq!(document.outcome(), ParseOutcome::Recovered);
        assert_eq!(error.byte_span(), 264..267);
        assert_eq!(&source[264..267], "for");
        assert!(matches!(error.reason, ParseErrorReason::UnexpectedToken(_)));
        assert!(error.expected.iter().any(|name| name == ","));
    }
    let first = &document.diagnostics()[0];
    assert_eq!(first.byte_span(), error.byte_span());
    assert_eq!(first.expected, error.expected);
    for errors in [
        selected(|| py::parse(source)).err().unwrap(),
        document.ast::<py::Module>().err().unwrap(),
    ] {
        assert_eq!(errors[0].byte_span(), error.byte_span());
        assert_eq!(errors[0].to_string(), error.to_string());
    }
}
