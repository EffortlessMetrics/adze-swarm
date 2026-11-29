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

#[test]
fn test_lexer_maximal_munch_and_string_boundaries() {
    // Keyword-prefix identifiers lex as one identifier, not keyword + suffix.
    assert_parses("letx;");
    assert_parses("let letx = 1;");
    assert_parses("_x;");
    // Decimal forms from the grammar regex: exponent, leading-dot, trailing-dot.
    assert_parses("let x = 1e5;");
    assert_parses("let x = 1e-5;");
    assert_parses("let x = .5;");
    assert_parses("let x = 1.;");
    assert_parses("let x = 1.5e+3;");
    // Escaped quotes do not terminate the string early.
    assert_parses(r#"let s = "a\"b";"#);
    assert_parses(r"let s = 'a\'b';");
}

#[test]
fn test_unterminated_strings_do_not_parse_cleanly() {
    for source in ["let s = 'unterminated;", "let s = \"unterminated;"] {
        let mut parser = adze::pure_parser::Parser::new();
        parser
            .set_language(adze_javascript::grammar::language())
            .expect("failed to construct adze-javascript language");
        let result = parser.parse_bytes(source.as_bytes());
        assert!(
            result.root.is_none() || !result.errors.is_empty(),
            "unterminated string must not parse cleanly: {source:?}"
        );
    }
}
