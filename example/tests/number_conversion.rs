//! Numeric sample grammars must preserve syntax when extraction overflows.
#![cfg(feature = "pure-rust")]

use adze::errors::{ParseError, ParseErrorReason};
use adze_example::{
    ambiguous_expr::grammar as operators, external_word_example::grammar as external,
    fielded_ambiguous_schema_contract::grammar as ambiguous,
    fielded_precedence_typed_cst_contract::grammar as precedence,
    fielded_typed_cst_contract::grammar as fields, object_like_contract::grammar as object,
    streaming_lex_modes::grammar as streaming,
};

fn overflow<T>(source: &str, result: Result<T, Vec<ParseError>>) -> ParseError {
    let Err(mut errors) = result else {
        panic!("{source:?} produced a value instead of a conversion error")
    };
    assert_eq!(errors.len(), 1, "{source:?}: {errors:?}");
    let error = errors.remove(0);
    let start = source.find("2147483648").unwrap();
    assert_eq!(error.byte_span(), start..start + 10);
    assert!(
        matches!(&error.reason, ParseErrorReason::ConversionFailed(message) if message.contains("too large")),
        "{source:?}: {error:?}"
    );
    error
}

macro_rules! check_overflow {
    ($grammar:ident, $ty:ident, $source:literal) => {{
        let doc = $grammar::parse_document($source).unwrap();
        assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
        assert!(doc.diagnostics().is_empty(), "{:?}", doc.diagnostics());
        let direct = overflow($source, $grammar::parse($source));
        let extracted = overflow($source, doc.ast::<$grammar::$ty>());
        assert_eq!(direct.to_string(), extracted.to_string());
    }};
}

#[test]
fn test_object_number_does_not_default_to_zero() {
    for value in [0, i32::MAX] {
        let result = object::parse(&format!("{{size: {value}}}")).unwrap();
        assert_eq!((result.key.as_str(), result.value), ("size", value));
    }
    check_overflow!(object, Object, "{size: 2147483648}");
}

#[test]
fn test_number_in_a_named_field_is_fallible() {
    assert_eq!(fields::parse("2147483647+").unwrap().left, i32::MAX);
    check_overflow!(fields, Pair, "2147483648+");
}

#[test]
fn test_number_in_a_precedence_expression_is_fallible() {
    assert_eq!(
        precedence::parse("2147483647").unwrap(),
        precedence::Expr::Number(i32::MAX)
    );
    check_overflow!(precedence, Expr, "2 + 3 * 2147483648");
}

#[test]
fn test_number_in_an_ambiguous_expression_is_fallible() {
    assert_eq!(
        ambiguous::parse("2147483647").unwrap(),
        ambiguous::Expr::Number(i32::MAX)
    );
    check_overflow!(ambiguous, Expr, "2+3+2147483648");
}

#[test]
fn test_ambiguous_operator_demo_reports_the_overflowing_operand() {
    let valid = "2147483647 - 0";
    let expected = operators::Expr::Binary(
        Box::new(operators::Expr::Number(i32::MAX)),
        "-".to_owned(),
        Box::new(operators::Expr::Number(0)),
    );
    assert_eq!(operators::parse(valid).unwrap(), expected);
    check_overflow!(operators, Expr, "2 * 2147483648 + 3");
    let clean = operators::parse_document(valid).unwrap();
    assert_eq!(clean.ast::<operators::Expr>().unwrap(), expected);
}

#[test]
fn test_number_before_a_streaming_line_break_is_fallible() {
    assert_eq!(
        streaming::parse("2147483647\n").unwrap(),
        streaming::Document::Line(Box::new(streaming::Expr::Number(i32::MAX)), ())
    );
    check_overflow!(streaming, Document, "2+2147483648\n");
}

#[test]
fn test_number_in_the_external_word_example_is_fallible() {
    assert!(matches!(
        external::parse("2147483647"),
        Ok(external::Statement::Expression(
            external::Expression::Number(i32::MAX)
        ))
    ));
    check_overflow!(external, Statement, "2147483648");
}
