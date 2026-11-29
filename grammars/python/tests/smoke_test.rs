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
fn test_python_parse_rejects_error_recovery() {
    adze_python::register_scanner();
    // Recovered roots containing error nodes must not be reported as Ok.
    assert!(adze_python::parse("1 + 2").is_err());
    assert!(adze_python::parse("x = \n").is_err());
}
