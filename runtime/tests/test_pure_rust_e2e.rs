//! Parse expressions end to end with a parser built by the macro and build script.

#![cfg(feature = "pure-rust")]

use adze_example::typed_ast_contract::mixed::{self, Expr};

/// Fully parenthesized form, so grouping is visible.
fn show(expr: &Expr) -> String {
    match expr {
        Expr::Number(value) => value.to_string(),
        Expr::Add(left, (), right) => format!("<{} {}>", show(left), show(right)),
        Expr::Group(_, (), inner, ()) => format!("({})", show(inner)),
        Expr::Bracket((), inner, ()) => format!("[{}]", show(inner)),
    }
}

#[test]
fn valid_expressions_produce_the_expected_values() {
    for (input, expected) in [
        ("123", "123"),
        ("1+2", "<1 2>"),
        ("(5+6)", "(<5 6>)"),
        ("1+2+3", "<<1 2> 3>"),
        ("1+(2+3)", "<1 (<2 3>)>"),
        ("((1))", "((1))"),
        ("[1]+2", "<[1] 2>"),
    ] {
        let parsed = mixed::parse(input).unwrap_or_else(|errors| panic!("{input}: {errors:?}"));
        assert_eq!(show(&parsed), expected, "{input}");
    }
}

#[test]
fn malformed_expressions_report_an_error_inside_the_input() {
    for input in [
        "", "(", ")", "+1", "1+", "1++2", "()", "(((", ")))", "1+(2", "1+2)", "(1+2", "(1]",
    ] {
        let errors = mixed::parse(input).expect_err(input);
        assert!(!errors.is_empty(), "{input:?}");
        for error in errors {
            assert!(
                error.start <= error.end && error.end <= input.len(),
                "{input:?}: {}..{}",
                error.start,
                error.end
            );
        }
    }
}

#[test]
fn a_long_expression_keeps_every_term() {
    // Typed values stop at 1,024 levels below the root, and this grammar
    // nests once per term. This is the longest expression that converts.
    let terms = 1025;
    let input = vec!["1"; terms].join("+");
    let mut expr = mixed::parse(&input).unwrap();
    let mut seen = 1;
    while let Expr::Add(left, (), right) = expr {
        assert_eq!(*right, Expr::Number(1));
        seen += 1;
        expr = *left;
    }
    assert_eq!(seen, terms);
}

#[test]
fn an_expression_past_the_typed_depth_limit_still_has_complete_syntax() {
    let input = vec!["1"; 1026].join("+");
    let document = mixed::parse_document(&input).unwrap();
    assert!(document.diagnostics().is_empty());
    let errors = mixed::parse(&input).unwrap_err();
    assert!(
        matches!(
            errors[0].reason,
            adze::errors::ParseErrorReason::RecursionLimit {
                depth: 1025,
                limit: 1024,
                ..
            }
        ),
        "{errors:?}"
    );
}
