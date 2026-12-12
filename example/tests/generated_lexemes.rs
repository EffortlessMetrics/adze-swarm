//! These inputs exercise generated lexers, mode selection and typed extraction.
#![cfg(feature = "pure-rust")]

use adze_example::{ini_file, lambda_calculus, regex_grammar, words};

#[test]
fn test_lowercase_identifier_respects_start_and_continuation() {
    use lambda_calculus::grammar::{Expr, parse};
    assert_eq!(parse("x0y").unwrap(), Expr::Var("x0y".into()));
    for input in ["9", "ABC", "_x", "xY", "x_"] {
        assert!(parse(input).is_err(), "{input:?}");
    }
}

#[test]
fn test_alphanumeric_matches_one_ascii_character_per_leaf() {
    use regex_grammar::grammar::{Regex, parse};
    assert_eq!(
        parse("a9").unwrap(),
        Regex::Concat(
            Box::new(Regex::Lit("a".into())),
            Box::new(Regex::Lit("9".into()))
        )
    );
    assert_eq!(
        parse("[A-z]").unwrap(),
        Regex::CharClass((), "A".into(), (), "z".into(), ())
    );
    for input in ["é", "_", "[aa-b]"] {
        assert!(parse(input).is_err(), "{input:?}");
    }
}

#[test]
fn test_negative_line_classes_stop_at_cr_and_lf() {
    use ini_file::grammar::parse;
    for input in [
        "[section]\nkey=value",
        "# note\r\n[s]\nk=v",
        "; comment\nkey=café",
        "#",
        ";",
    ] {
        let parsed = parse(input);
        assert!(parsed.is_ok(), "{input:?} gave {parsed:?}");
    }
    assert!(parse("key=").is_err());
    assert!(parse("key=\n").is_err());
}

#[test]
fn test_word_token_stays_within_its_declared_class() {
    use words::grammar::parse;
    for input in ["if hello", "if iffy", "if hello_world", "if ___"] {
        let parsed = parse(input);
        assert!(parsed.is_ok(), "{input:?} gave {parsed:?}");
    }
    for input in ["ifhello", "if HELLO", "if hello2", "if 7", "if"] {
        assert!(parse(input).is_err(), "{input:?}");
    }
}

#[test]
fn test_quoted_key_matches_empty_unicode_and_unescaped_backslash() {
    use adze_example::json_like::grammar::parse;
    for input in [r#"{ "": 1 }"#, r#"{ "λ": 2, "x": 3 }"#, r#"{"key\":7}"#] {
        let result = parse(input);
        assert!(result.is_ok(), "{input:?} gave {result:?}");
    }
    for input in [r#"{ "key: 7 }"#, r#"{"a\"b": 3}"#] {
        assert!(parse(input).is_err(), "{input:?}");
    }
}

#[test]
fn test_horizontal_space_is_extra_but_does_not_swallow_newline() {
    use adze_example::streaming_lex_modes::grammar::parse;
    for input in ["1 \t+ 2\n", "1+\t2 \n"] {
        let result = parse(input);
        assert!(result.is_ok(), "{input:?} gave {result:?}");
    }
    assert!(parse("1 + 2 ").is_err());
}

#[test]
fn test_word_after_keyword_prefix_is_a_single_identifier() {
    use adze_example::external_word_example::grammar::parse;
    for input in ["_x2", "ifx", "a01", "if hello:"] {
        assert!(parse(input).is_ok(), "{input:?}");
    }
    assert!(parse("if").is_err());
}

#[test]
fn test_large_number_after_quoted_key_returns_its_conversion_error() {
    use adze_example::json_like::grammar::{Object, parse, parse_document};
    let input = r#"{ "λ": 2147483648 }"#;
    let doc = parse_document(input).unwrap();
    assert!(doc.diagnostics().is_empty());
    for result in [parse(input), doc.ast::<Object>()] {
        let errors = result.unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(&input[errors[0].start..errors[0].end], "2147483648");
        assert!(matches!(
            errors[0].reason,
            adze::errors::ParseErrorReason::ConversionFailed(_)
        ));
    }
}
