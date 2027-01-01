//! Blocks that end with a value, reserved names, and the names of tokens in
//! error messages (#875).

use adze::errors::ParseErrorReason;
use adze_example::block_values::grammar::{Block, Body, Expr, LambdaBody, Stmt, parse};

fn body(source: &str) -> Option<Body> {
    let block: Block = parse(source).unwrap_or_else(|errors| panic!("{source}: {errors:?}"));
    block.body
}

#[test]
fn test_block_forms_exact_values() {
    assert_eq!(body("{}"), None);
    assert_eq!(
        body("{ 1_000 }"),
        Some(Body::Value(Box::new(Expr::Number(1000))))
    );
    for source in ["{ 1_ }", "{ 1__2 }"] {
        assert!(parse(source).is_err(), "{source}");
    }
    for (source, count, value) in [
        ("{ let a = 1; }", 1, None),
        ("{ 1; 2; }", 2, None),
        ("{ 1; let a = 2; 3 }", 2, Some(Expr::Number(3))),
        ("{ 1; 2.5 }", 1, Some(Expr::Decimal(2.5))),
    ] {
        let Some(Body::Stmts(statements, last)) = body(source) else {
            panic!("{source}: expected statements");
        };
        assert_eq!(statements.len(), count, "{source}");
        assert_eq!(last.as_deref(), value.as_ref(), "{source}");
    }
}

#[test]
fn test_lambda_body_takes_the_whole_sum() {
    let Some(Body::Value(value)) = body("{ |x| x + 1 }") else {
        panic!("expected a value");
    };
    let Expr::Lambda(_, _, _, LambdaBody::Value(sum)) = *value else {
        panic!("expected a lambda");
    };
    assert!(matches!(*sum, Expr::Add(..)));

    let Some(Body::Stmts(statements, None)) = body("{ let f = |x| { x; 1 }; }") else {
        panic!("expected one statement");
    };
    assert!(matches!(
        statements.as_slice(),
        [Stmt::Let(
            _,
            _,
            _,
            Expr::Lambda(_, _, _, LambdaBody::Block(_)),
            _
        )]
    ));
}

#[test]
fn test_keyword_as_name_is_refused_at_the_name() {
    let errors = parse("{ let let = 1; }").expect_err("a reserved name");
    let [error] = errors.as_slice() else {
        panic!("{errors:?}");
    };
    assert!(
        matches!(&error.reason, ParseErrorReason::ConversionFailed(m) if m.contains("keyword"))
    );
    assert_eq!(error.byte_span(), 6..9);
    assert!(parse("{ let letter = 1; }").is_ok());
}

#[test]
fn test_expected_tokens_have_plain_names() {
    let source = "{ let a = ; }";
    let errors = parse(source).expect_err("a missing value");
    let first = errors.first().expect("an error");
    assert_eq!(first.byte_span(), 10..11);
    assert_eq!(
        first.expected,
        ["decimal number", "identifier", "number", "string", "|"]
    );
}
