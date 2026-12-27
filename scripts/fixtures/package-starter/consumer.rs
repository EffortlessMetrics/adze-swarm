//! Copy into the installed CLI's generated calc/tests directory only after
//! the original three tests have passed, then run it as its own test target.

use adze::document::ParseOutcome;
use adze::errors::ParseErrorReason;
use calc::grammar::{self, Expr};

#[test]
fn clean_typed_value_and_document_agree() {
    use Expr::{Add, Mul, Number};
    for (source, end) in [
        ("1 + 2 * 3", (0, 9)),
        ("1 +\n2 * 3", (1, 5)),
        ("1 +\r\n2 * 3", (1, 5)),
    ] {
        let typed = grammar::parse(source).expect("valid arithmetic");
        assert_eq!(
            typed,
            Add(
                Box::new(Number(1)),
                (),
                Box::new(Mul(Box::new(Number(2)), (), Box::new(Number(3)))),
            )
        );
        let doc = grammar::parse_document(source).expect("arithmetic document");
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert_eq!(doc.source_bytes(), source.as_bytes());
        assert!(doc.diagnostics().is_empty());
        assert!(!doc.tree().has_errors());
        let root = doc.tree().root();
        assert_eq!(root.kind_name(), Some("source_file"));
        assert_eq!(root.byte_range(), 0..source.len());
        assert_eq!(root.utf8_text().unwrap(), source);
        let points = root.point_range();
        assert_eq!((points.start.row, points.start.column), (0, 0));
        assert_eq!((points.end.row, points.end.column), end);
        let expression = root.child(0).expect("language root");
        assert_eq!(expression.kind_name(), Some("Expr"));
        assert_eq!(expression.byte_range(), root.byte_range());
        assert_eq!(doc.ast::<Expr>().expect("typed document projection"), typed);

        let mut nodes = vec![root];
        let mut literals = Vec::new();
        while let Some(node) = nodes.pop() {
            if node.child_count() == 0 && !node.is_extra() {
                let text = source.get(node.byte_range()).expect("UTF-8 leaf range");
                if let Ok(number) = text.parse::<i32>() {
                    literals.push((number, node.byte_range()));
                }
            }
            for index in (0..node.child_count()).rev() {
                nodes.push(node.child(index).unwrap());
            }
        }
        let n = source.len();
        assert_eq!(literals, [(1, 0..1), (2, n - 5..n - 4), (3, n - 1..n)]);
    }
}

#[test]
fn invalid_and_recovered_syntax_do_not_return_a_prefix() {
    use ParseOutcome::Recovered;
    for (source, outcome, found, span, position, expected) in [
        ("17@", Recovered, "@", 2..3, (0, 2), "end of input"),
        ("1 + @", Recovered, "@", 4..5, (0, 4), "number"),
        ("1 +", Recovered, "end of input", 3..3, (0, 3), "number"),
        ("1 +\n🌳", Recovered, "🌳", 4..8, (1, 0), "number"),
        ("1 +\r\n🌳", Recovered, "🌳", 5..9, (1, 0), "number"),
    ] {
        let doc = grammar::parse_document(source).expect("diagnostic document");
        assert_eq!(doc.outcome(), outcome, "{source:?}");
        assert_eq!(doc.source_text(), source);
        assert!(doc.tree().has_errors());
        let diagnostic = doc.diagnostics().first().expect("syntax diagnostic");
        assert_eq!(diagnostic.found.as_deref(), Some(found));
        assert!(diagnostic.expected.iter().any(|token| token == expected));
        assert_eq!(diagnostic.byte_span(), span);
        let point = diagnostic.point_range;
        assert_eq!((point.start.row, point.start.column), position);
        assert_eq!(point.end.row, position.0);
        assert_eq!(point.end.column, position.1 + span.len() as u32);
        let rendered = diagnostic.display_with_source(source).to_string();
        assert!(rendered.contains(&format!("bytes {}..{}", span.start, span.end)));
        assert!(rendered.contains('^'), "{rendered}");
        for errors in [
            grammar::parse(source).expect_err("no prefix success"),
            doc.ast::<Expr>()
                .expect_err("no typed value after recovery"),
        ] {
            assert_eq!(errors.len(), doc.diagnostics().len(), "{source:?}");
            for (error, fact) in errors.iter().zip(doc.diagnostics()) {
                assert_eq!(error.byte_span(), fact.byte_span());
                assert_eq!(error.expected, fact.expected);
                if fact.found.as_deref() == Some("end of input") {
                    assert!(matches!(error.reason, ParseErrorReason::UnexpectedEof));
                } else {
                    assert!(matches!(error.reason, ParseErrorReason::UnexpectedToken(_)));
                }
            }
        }
    }
}

#[test]
fn overflow_is_a_conversion_error_on_a_clean_tree() {
    for value in [0, i32::MAX] {
        let source = value.to_string();
        assert_eq!(grammar::parse(&source).unwrap(), Expr::Number(value));
        let doc = grammar::parse_document(&source).unwrap();
        assert_eq!(doc.ast::<Expr>().unwrap(), Expr::Number(value));
    }
    for (source, span) in [
        ("2147483648".to_string(), 0..10),
        ("1 + 2147483648".to_string(), 4..14),
        ("9".repeat(80), 0..80),
    ] {
        let doc = grammar::parse_document(&source).expect("valid numeric syntax");
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert!(doc.diagnostics().is_empty());
        assert!(!doc.tree().has_errors());
        for errors in [
            grammar::parse(&source).expect_err("overflow must fail"),
            doc.ast::<Expr>().expect_err("document overflow must fail"),
        ] {
            let [error] = errors.as_slice() else {
                panic!("expected one conversion error for {source:?}, got {errors:?}");
            };
            assert_eq!(error.byte_span(), span);
            assert!(
                matches!(&error.reason, ParseErrorReason::ConversionFailed(message) if !message.is_empty())
            );
        }
    }
}
