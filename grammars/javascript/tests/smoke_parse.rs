//! Smoke/contract tests: ordinary JavaScript programs must parse cleanly
//! through the pure-Rust parser (identifiers, numbers, strings, declarations).

fn assert_parses(source: &str) {
    let mut parser = adze::pure_parser::Parser::new();
    parser
        .set_language(adze_javascript::grammar::language())
        .expect("failed to construct adze-javascript language");
    let result = parser.parse_bytes(source.as_bytes());
    assert!(
        result.root.is_some(),
        "expected parse root for {source:?}, errors: {:?}",
        result.errors
    );
    assert!(
        result.errors.is_empty(),
        "expected zero errors for {source:?}, got: {:?}",
        result.errors
    );
}

#[test]
fn test_variable_declarations_parse_without_errors() {
    assert_parses("let x = 1;");
    assert_parses("var answer = 42;");
    assert_parses("const name = 'adze';");
    assert_parses("let $el = \"hi\";");
}

#[test]
fn test_function_and_expression_programs_parse_without_errors() {
    assert_parses("function f(a) { return a; }");
    assert_parses("x;");
    assert_parses("let x = 1 + 2;");
    assert_parses("let pi = 3.14;");
}
