// Smoke tests for Python parsing with the pure-Rust implementation.

#[test]
fn test_python_language_exists() {
    let _language = &adze_python::grammar_python::LANGUAGE;
    assert!(adze_python::grammar_python::LANGUAGE.symbol_count > 0);
    assert!(adze_python::grammar_python::LANGUAGE.version == 15);
}

#[test]
fn test_simple_python_parse() {
    adze_python::register_scanner();
    for source in ["pass\n", "x = 1\n", "1 + 2\n", "def hello():\n    pass\n"] {
        let root = adze_python::parse(source)
            .unwrap_or_else(|e| panic!("{source:?} must parse cleanly: {e}"));
        assert_eq!(root.kind(), "Module", "{source:?} root must be Module");
        assert!(!root.has_error(), "{source:?} must not contain error nodes");
    }
}

#[test]
fn test_python_parse_without_trailing_newline() {
    adze_python::register_scanner();
    for source in [
        "pass",
        "x = 1",
        "1 + 2",
        "x = 1\ny = 2",
        "def hello():\n    pass",
    ] {
        let root = adze_python::parse(source)
            .unwrap_or_else(|e| panic!("{source:?} must parse cleanly at EOF: {e}"));
        assert_eq!(root.kind(), "Module", "{source:?} root must be Module");
        assert!(!root.has_error(), "{source:?} must not contain error nodes");
    }
}

#[test]
fn test_python_parse_rejects_error_recovery() {
    adze_python::register_scanner();
    // Recovered roots containing error nodes must not be reported as Ok.
    assert!(adze_python::parse("x = \n").is_err());
    assert!(adze_python::parse("x = ").is_err());
}

#[test]
fn test_python_decimal_and_line_ending_forms() {
    adze_python::register_scanner();
    // End-to-end witness for the generated DecimalNumber lexer candidate and
    // single-char `\s` lowering (CRLF, tab indent, multi-statement modules).
    for source in [
        "x = 1.5e-3\n",
        "x = .5\n",
        "x = 1.\n",
        "x = 1e10\n",
        "pass\r\n",
        "x = 1\r\n",
        "x = 1\ny = 2\n",
        "def hello():\n\tpass\n",
        "f(1, 2)\n",
        "f()\n",
        "f( )\n",
        "f(  1, 2  )\n",
        "def hello(  ):\n    pass\n",
    ] {
        let root = adze_python::parse(source)
            .unwrap_or_else(|e| panic!("{source:?} must parse cleanly: {e}"));
        assert_eq!(root.kind(), "Module", "{source:?} root must be Module");
        assert!(!root.has_error(), "{source:?} must not contain error nodes");
    }
    for source in [
        "x = 1.5.5\n",
        "x = 1abc\n",
        "x = .\n",
        "x = 1e+\n",
        // Glued statements without a newline separator are not two
        // statements; only the final statement may omit its newline (EOF).
        "pass pass\n",
        "x = 1 y = 2\n",
    ] {
        assert!(
            adze_python::parse(source).is_err(),
            "{source:?} must reject"
        );
    }
}

#[test]
fn test_python_constant_keywords_and_longer_identifiers() {
    adze_python::register_scanner();
    for (word, kind) in [
        ("True", "TrueLiteral"),
        ("False", "FalseLiteral"),
        ("None", "NoneLiteral"),
        ("Trueish", "Identifier"),
        ("False_2", "Identifier"),
        ("None日本語", "Identifier"),
        ("true", "Identifier"),
    ] {
        let source = format!("x = {word}\n");
        let root = adze_python::parse(&source).unwrap_or_else(|e| panic!("{word}: {e}"));
        let mut pending = vec![&root];
        let mut kinds = Vec::new();
        while let Some(node) = pending.pop() {
            if matches!(
                node.kind(),
                "TrueLiteral" | "FalseLiteral" | "NoneLiteral" | "Identifier"
            ) {
                kinds.push((node.kind(), node.start_byte()..node.end_byte()));
            }
            pending.extend(node.children().iter().rev());
        }
        assert_eq!(
            kinds,
            [("Identifier", 0..1), (kind, 4..4 + word.len())],
            "{source:?}"
        );
    }
}
