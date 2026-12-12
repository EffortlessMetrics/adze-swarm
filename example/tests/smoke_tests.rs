//! Smoke tests to ensure both pure-rust and c-backend work correctly

#[cfg(feature = "pure-rust")]
#[test]
fn generated_language_entry_points_refer_to_their_own_module() {
    use adze_example::arithmetic::{generated, grammar};

    // The same parser is included by both the macro and the inspection module.
    let entry: extern "C" fn() -> *const adze::pure_parser::TSLanguage =
        grammar::tree_sitter_arithmetic;
    assert!(std::ptr::eq(entry(), grammar::language()));
    assert!(std::ptr::eq(
        generated::tree_sitter_arithmetic(),
        &generated::LANGUAGE
    ));
}

// Pure-Rust backend tests
#[cfg(feature = "pure-rust")]
#[test]
fn test_basic_parsing() {
    // Basic smoke test - parse a simple arithmetic expression
    use adze_example::arithmetic::grammar;

    let input = "1 - 2 * 3";
    let result = grammar::parse(input);

    assert!(
        result.is_ok(),
        "Failed to parse basic arithmetic expression"
    );

    // Verify we got some result
    let expr = result.unwrap();
    // Just check it's not completely broken - actual parsing tests are elsewhere
    assert!(matches!(
        expr,
        grammar::Expression::Sub(_, _, _)
            | grammar::Expression::Mul(_, _, _)
            | grammar::Expression::Number(_)
    ));
}

// C backend tests
#[cfg(feature = "c-backend")]
#[test]
fn test_c_backend_language_function() {
    // Ensure the C backend's tree_sitter_* function is available and non-null
    unsafe {
        let lang_ptr = adze_example::arithmetic::tree_sitter_arithmetic();
        assert!(
            !lang_ptr.is_null(),
            "tree_sitter_arithmetic() returned null"
        );

        // Basic sanity check on the language struct
        let version = (*lang_ptr).version;
        assert!(version > 0, "Language version should be positive");
    }
}

#[cfg(feature = "pure-rust")]
#[test]
fn test_pure_rust_no_c_symbols() {
    // This test just needs to compile and run - it verifies we're not
    // accidentally pulling in C symbols in pure-rust mode
    use adze_example::arithmetic::grammar;

    let result = grammar::parse("42");
    assert!(result.is_ok());

    // Verify we got the expected number
    if let Ok(grammar::Expression::Number(n)) = result {
        assert_eq!(n, 42);
    } else {
        panic!("Expected Number(42)");
    }
}

#[cfg(feature = "pure-rust")]
#[test]
fn test_multiple_grammars_available() {
    // Verify that multiple grammars are available

    // Test arithmetic grammar
    {
        use adze_example::arithmetic::grammar;
        assert!(grammar::parse("1 - 1").is_ok());
    }

    // Test repetitions grammar
    {
        use adze_example::repetitions::grammar;
        let list = grammar::parse("1,2,3").unwrap();
        assert_eq!(
            list.numbers
                .value
                .iter()
                .map(|item| item.value)
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
    }

    {
        use adze_example::words::grammar;
        assert!(grammar::parse("if world").is_ok());
        assert!(grammar::parse("hello world").is_err());
    }
}

#[cfg(feature = "pure-rust")]
#[test]
fn test_error_recovery() {
    use adze_example::arithmetic::grammar;
    for (input, span) in [("1 -", (3, 3)), ("1 @ 2", (2, 3))] {
        let errors = grammar::parse(input).unwrap_err();
        let error = errors.first().expect("expected a recovery diagnostic");
        assert_eq!((error.start, error.end), span, "{input}");
    }
}

// C backend multi-grammar test
#[cfg(feature = "c-backend")]
#[test]
fn test_c_backend_multiple_grammars() {
    // Test that multiple grammar language functions are available
    unsafe {
        let arith_lang = adze_example::arithmetic::tree_sitter_arithmetic();
        assert!(!arith_lang.is_null());

        let words_lang = adze_example::words::tree_sitter_words();
        assert!(!words_lang.is_null());

        let reps_lang = adze_example::repetitions::tree_sitter_repetitions();
        assert!(!reps_lang.is_null());
    }
}
