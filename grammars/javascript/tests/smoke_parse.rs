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

/// Declarator witness for the byte-4 identifier rejection: in
/// `let x = 1;` the identifier at byte 4 must be produced by the generated
/// lexer (token 14 in the declarator lex state, alongside whitespace 34),
/// matched as a `VariableDeclarator` id, and accepted by the parse table.
/// A lexer that returns no token there surfaces as `found: 0` against
/// `expected: [14, 34]`, and a recovered tree must not satisfy this test:
/// the typed declarator id and its byte span are asserted exactly.
#[test]
fn test_declarator_identifier_at_byte_4_witness() {
    let source = "let x = 1;";
    assert_parses(source);

    let document = adze_javascript::grammar::parse_document(source).expect("document should parse");
    let program: adze_javascript::grammar::Program =
        document.ast().expect("typed program should extract");
    let adze_javascript::grammar::Statement::Variable(declaration) = &program.statements[0] else {
        panic!("first statement must be a variable declaration");
    };
    assert_eq!(declaration.declarations.len(), 1);
    assert_eq!(declaration.declarations[0].id.name, "x");

    // The Identifier node covering the declarator id starts at byte 4.
    let mut parser = adze::pure_parser::Parser::new();
    parser
        .set_language(adze_javascript::grammar::language())
        .expect("failed to construct adze-javascript language");
    let result = parser.parse_bytes(source.as_bytes());
    let root = result.root.expect("parse root");
    let mut stack = vec![&root];
    let mut identifier_start = None;
    while let Some(node) = stack.pop() {
        if node.kind() == "Identifier" {
            identifier_start = Some(node.start_byte());
        }
        stack.extend(node.children());
    }
    assert_eq!(identifier_start, Some(4));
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
