//! #864: fallible leaf transforms must surface structured conversion
//! diagnostics instead of panicking or silently defaulting.

use adze::errors::{ParseError, ParseErrorReason};

fn first_error(errors: &[ParseError]) -> &ParseError {
    errors
        .first()
        .expect("conversion failure should return at least one structured error")
}

#[test]
fn checked_leaf_missing_transform_is_a_structured_failure() {
    use adze::{Extract, WithLeaf, pure_parser::ParsedNode};

    let node = ParsedNode::builder(1, vec![], 2, 4).build();
    for (node, span) in [(Some(&node), 2..4), (None, 7..7)] {
        let error = WithLeaf::<usize>::try_extract(node, b"xxok", 7, None).unwrap_err();
        assert_eq!(error.byte_span(), span);
        assert!(matches!(
            error.reason,
            ParseErrorReason::ConversionFailed(message) if message.contains("no transform")
        ));
    }
}

#[test]
fn checked_leaf_rejects_invalid_text_before_an_empty_accepting_transform() {
    use adze::{Extract, WithLeaf, pure_parser::ParsedNode};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let transform = |text: &str| {
        CALLS.fetch_add(1, Ordering::SeqCst);
        text.to_uppercase()
    };
    let node = ParsedNode::builder(1, vec![], 2, 4).build();
    for source in [b"xx\xff!".as_slice(), b"xxa", "xπx".as_bytes()] {
        let error =
            WithLeaf::<String>::try_extract(Some(&node), source, 0, Some(&transform)).unwrap_err();
        assert_eq!(error.byte_span(), 2..4);
        assert!(matches!(
            error.reason,
            ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    }
    for (token, bytes, expected) in [
        (Some(&node), "xxλ".as_bytes(), "Λ"),
        (None, b"".as_slice(), ""),
    ] {
        assert_eq!(
            WithLeaf::<String>::try_extract(token, bytes, 2, Some(&transform)).unwrap(),
            expected
        );
    }
    assert_eq!(CALLS.load(Ordering::SeqCst), 2);
}

#[test]
fn checked_leaf_string_rejects_invalid_text_without_changing_infallible_defaults() {
    use adze::{Extract, pure_parser::ParsedNode};
    let node = ParsedNode::builder(1, vec![], 1, 3).build();
    for source in [b"x\xff!".as_slice(), b"xx"] {
        assert_eq!(String::extract(Some(&node), source, 0, None), "");
        let error = String::try_extract(Some(&node), source, 0, None).unwrap_err();
        assert_eq!(error.byte_span(), 1..3);
        assert!(matches!(
            error.reason,
            ParseErrorReason::ConversionFailed(_)
        ));
    }
    assert_eq!(String::try_extract(None, b"", 9, None).unwrap(), "");
    assert_eq!(
        String::try_extract(Some(&node), "xπ".as_bytes(), 0, None).unwrap(),
        "π"
    );
}

#[test]
fn checked_leaf_trivia_may_shorten_but_never_extend_a_token() {
    use adze::{Extract, WithLeaf, WithTryLeaf, pure_parser::ParsedNode};
    let extra = |start, end| {
        ParsedNode::builder(2, vec![], start, end)
            .is_extra(true)
            .build()
    };
    let node = ParsedNode::builder(1, vec![extra(2, 3)], 1, 3).build();
    assert_eq!(
        String::try_extract(Some(&node), b"xa ", 0, None).unwrap(),
        "a"
    );
    assert_eq!(
        WithLeaf::<usize>::try_extract(Some(&node), b"xa ", 0, Some(&str::len)).unwrap(),
        1
    );

    // The child is outside its token. An unrelated following byte cannot
    // become part of a conversion merely because the source contains it.
    for outside in [extra(3, 4), extra(0, 1)] {
        let node = ParsedNode::builder(1, vec![outside], 1, 2).build();
        let source = b"xab ";
        for error in [
            String::try_extract(Some(&node), source, 0, None).unwrap_err(),
            WithLeaf::<usize>::try_extract(Some(&node), source, 0, Some(&str::len)).unwrap_err(),
            WithTryLeaf::<usize>::try_extract(Some(&node), source, 0, Some(&|s| Ok(s.len())))
                .unwrap_err(),
        ] {
            assert_eq!(error.byte_span(), 1..2);
            assert!(matches!(
                error.reason,
                ParseErrorReason::ConversionFailed(_)
            ));
        }
    }
}

#[test]
fn checked_leaf_requires_a_complete_ordered_trivia_suffix() {
    use adze::{Extract, WithLeaf, WithTryLeaf, pure_parser::ParsedNode};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let observed = |s: &str| {
        CALLS.fetch_add(1, Ordering::SeqCst);
        s.len()
    };
    let extra = |start, end| {
        ParsedNode::builder(2, vec![], start, end)
            .is_extra(true)
            .build()
    };
    for (bytes, extras) in [
        (b"xa\xff".as_slice(), vec![extra(2, 4)]),
        (b"xa\xff".as_slice(), vec![extra(2, 1)]),
        (b"xa \xff".as_slice(), vec![extra(2, 3)]),
        (b"xa \xff ".as_slice(), vec![extra(2, 3), extra(4, 5)]),
        (b"xa  ".as_slice(), vec![extra(2, 3), extra(3, 5)]),
        (b"xa  ".as_slice(), vec![extra(2, 4), extra(3, 4)]),
        (b"xa  ".as_slice(), vec![extra(3, 4), extra(2, 3)]),
        (
            b"xa  ".as_slice(),
            vec![extra(2, 4), ParsedNode::builder(3, vec![], 3, 4).build()],
        ),
        (
            b"xa  ".as_slice(),
            vec![ParsedNode::builder(3, vec![], 1, 3).build(), extra(2, 4)],
        ),
    ] {
        let node = ParsedNode::builder(1, extras, 1, bytes.len()).build();
        let ordinary = WithLeaf::<usize>::try_extract(Some(&node), bytes, 0, Some(&observed));
        let fallible = WithTryLeaf::<usize>::try_extract(
            Some(&node),
            bytes,
            0,
            Some(&|s| {
                CALLS.fetch_add(1, Ordering::SeqCst);
                Ok(s.len())
            }),
        );
        assert_eq!(CALLS.load(Ordering::SeqCst), 0);
        for error in [
            ordinary.unwrap_err(),
            fallible.unwrap_err(),
            String::try_extract(Some(&node), bytes, 0, None).unwrap_err(),
        ] {
            assert_eq!(error.byte_span(), 1..bytes.len());
            assert!(matches!(
                error.reason,
                ParseErrorReason::ConversionFailed(_)
            ));
        }
    }
    let node = ParsedNode::builder(1, vec![extra(3, 4), extra(4, 6)], 1, 6).build();
    assert_eq!(
        String::try_extract(Some(&node), "xλ \r\n".as_bytes(), 0, None).unwrap(),
        "λ"
    );
    assert_eq!(
        WithLeaf::<usize>::try_extract(Some(&node), "xλ \r\n".as_bytes(), 0, Some(&observed))
            .unwrap(),
        2
    );
    assert_eq!(CALLS.load(Ordering::SeqCst), 1);
}

#[test]
fn checked_leaf_generated_ordinary_transform_uses_the_actual_node_range() {
    use adze::{Extract, pure_parser::ParsedNode};
    use adze_example::typed_ast_contract::string_atom::{self, Atom};
    struct Root(ParsedNode);
    impl Extract<Self> for Root {
        type LeafFn = ();
        fn extract(node: Option<&ParsedNode>, _: &[u8], _: usize, _: Option<&()>) -> Self {
            Self(node.unwrap().clone())
        }
    }

    for (input, expected) in [
        ("hello", Atom::Text(1, "hello".into())),
        (
            "@",
            Atom::Label {
                tag: 2,
                title: "@".into(),
            },
        ),
    ] {
        assert_eq!(string_atom::parse(input).unwrap(), expected);
        let document = string_atom::parse_document(input).unwrap();
        assert_eq!(document.ast::<Atom>().unwrap(), expected);
        let Root(node) = document.ast::<Root>().unwrap();
        assert_eq!(
            Atom::try_extract(Some(&node), input.as_bytes(), 0, None).unwrap(),
            expected
        );
        for bytes in [vec![0xff; input.len()], Vec::new()] {
            let error = Atom::try_extract(Some(&node), &bytes, 0, None).unwrap_err();
            assert_eq!(error.byte_span(), 0..input.len());
            assert!(matches!(
                error.reason,
                ParseErrorReason::ConversionFailed(_)
            ));
        }
        assert_eq!(document.ast::<Atom>().unwrap(), expected);
    }
}

#[test]
fn implicit_primitive_leaf_compatibility_and_bad_bytes() {
    use adze::Extract;
    use adze::pure_parser::ParsedNode;

    let node = ParsedNode::builder(1, vec![], 1, 4).build();
    assert_eq!(
        <u8 as Extract<u8>>::extract(Some(&node), b"x256", 0, None),
        0
    );
    for source in [b"x256".as_slice(), b"x\xff\xff\xff", b"x1"] {
        let error = <u8 as Extract<u8>>::try_extract(Some(&node), source, 0, None).unwrap_err();
        assert_eq!(error.byte_span(), 1..4);
        assert!(matches!(
            error.reason,
            ParseErrorReason::ConversionFailed(_)
        ));
    }
    assert_eq!(
        <i8 as Extract<i8>>::try_extract(Some(&node), b"x-42", 0, None).unwrap(),
        -42
    );
    assert_eq!(
        <f32 as Extract<f32>>::try_extract(Some(&node), b"x1.5", 0, None).unwrap(),
        1.5
    );
    let invalid_float =
        <f64 as Extract<f64>>::try_extract(Some(&node), b"x1e-", 0, None).unwrap_err();
    assert_eq!(invalid_float.byte_span(), 1..4);
    assert!(
        matches!(invalid_float.reason, ParseErrorReason::ConversionFailed(s) if s.contains("f64"))
    );
    let missing = <bool as Extract<bool>>::try_extract(None, b"", 17, None).unwrap_err();
    assert_eq!(missing.byte_span(), 17..17);
    assert!(matches!(
        missing.reason,
        ParseErrorReason::ConversionFailed(_)
    ));
}

#[test]
fn implicit_primitive_nested_conversion_reports_only_the_token() {
    #[cfg(all(feature = "glr", feature = "runtime-e2e"))]
    use adze::glr_streaming_runtime::{TrueGlrParseRoute, last_true_glr_parse_route};
    use adze_example::fallible_transforms::primitive_binary::{self, Expr};

    let good = "1 + 255 ";
    let expected = Expr::Binary(
        Box::new(Expr::Number(1)),
        "+".into(),
        Box::new(Expr::Number(255)),
    );
    assert_eq!(primitive_binary::parse(good).unwrap(), expected);
    for digits in ["256".to_owned(), "9".repeat(4096)] {
        let text = format!("1 +\n{digits}  ");
        let document = primitive_binary::parse_document(&text).unwrap();
        assert_eq!(document.outcome(), adze::document::ParseOutcome::Complete);
        #[cfg(all(feature = "glr", feature = "runtime-e2e"))]
        assert_eq!(
            last_true_glr_parse_route(),
            Some(TrueGlrParseRoute::StreamingDriver)
        );
        let direct = primitive_binary::parse(&text).unwrap_err();
        #[cfg(all(feature = "glr", feature = "runtime-e2e"))]
        assert_eq!(
            last_true_glr_parse_route(),
            Some(TrueGlrParseRoute::StreamingDriver)
        );
        let retained = document.ast::<Expr>().unwrap_err();
        for errors in [direct, retained] {
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), 4..4 + digits.len());
            let span = errors[0].source_span(text.as_bytes());
            assert_eq!((span.start.line, span.start.column), (2, 1));
            assert_eq!((span.end.line, span.end.column), (2, 1 + digits.len()));
            assert!(
                matches!(&errors[0].reason, ParseErrorReason::ConversionFailed(s) if s.contains("u8") && s.len() <= 256)
            );
        }
    }
    assert_eq!(primitive_binary::parse(good).unwrap(), expected);
}

#[test]
fn implicit_primitive_leaves_never_default_on_conversion_failure() {
    use adze_example::fallible_transforms::primitive::{self, Entry};
    for (source, count, enabled) in [("λ0false", 0, false), ("λ255true", 255, true)] {
        let expected = Entry {
            prefix: "λ".into(),
            count,
            enabled,
        };
        assert_eq!(primitive::parse(source).unwrap(), expected);
        let document = primitive::parse_document(source).unwrap();
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.ast::<Entry>().unwrap(), expected);
    }
    let mut wrong = Vec::new();
    for (source, bytes, expected_type) in [("λ256true", 2..5, "u8"), ("λ7yes", 3..6, "bool")] {
        let document = primitive::parse_document(source).unwrap();
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.outcome(), adze::document::ParseOutcome::Complete);
        let direct = primitive::parse(source);
        let retained = document.ast::<Entry>();
        let root = document.tree().root();
        assert_eq!(root.kind_name(), Some("source_file"));
        let entry = root.child(0).unwrap();
        assert_eq!(entry.kind_name(), Some("Entry"));
        let selected = document
            .ast_from_node::<Entry>(entry.node_id())
            .map(|ast| ast.into_value());
        let mut previous = None;
        for (path, result) in [
            ("parse", direct),
            ("ast", retained),
            ("ast_from_node", selected),
        ] {
            let errors = match result {
                Ok(value) => {
                    wrong.push(format!("{path}({source:?}) gave {value:?}"));
                    continue;
                }
                Err(errors) => errors,
            };
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), bytes);
            let span = errors[0].source_span(source.as_bytes());
            assert_eq!((span.start.line, span.start.column), (1, bytes.start + 1));
            assert_eq!((span.end.line, span.end.column), (1, bytes.end + 1));
            let ParseErrorReason::ConversionFailed(message) = &errors[0].reason else {
                panic!("expected conversion error: {:?}", errors[0]);
            };
            assert!(message.contains(expected_type), "{message}");
            if let Some(first) = previous.replace(message.clone()) {
                assert_eq!(&first, message);
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn fallible_transform_valid_and_boundary_values_parse() {
    use adze_example::typed_ast_contract::grammar::Expr;

    assert_eq!(
        adze_example::typed_ast_contract::grammar::parse("42").expect("valid integer"),
        Expr::Number(42)
    );
    assert_eq!(
        adze_example::typed_ast_contract::grammar::parse("2147483647")
            .expect("i32::MAX must remain valid"),
        Expr::Number(i32::MAX)
    );
}

#[test]
fn integer_overflow_names_the_type_and_its_limits() {
    use adze::{Extract, WithTryLeaf, pure_parser::ParsedNode};

    fn failure<T: std::fmt::Debug>(
        text: &str,
        convert: &<WithTryLeaf<T> as Extract<T>>::LeafFn,
    ) -> String {
        let node = ParsedNode::builder(1, vec![], 0, text.len()).build();
        let error = WithTryLeaf::<T>::try_extract(Some(&node), text.as_bytes(), 0, Some(convert))
            .expect_err("text is out of range");
        assert_eq!(error.byte_span(), 0..text.len());
        match error.reason {
            ParseErrorReason::ConversionFailed(message) => message,
            other => panic!("expected a conversion failure, got {other:?}"),
        }
    }

    assert_eq!(
        failure::<u16>("65536", &|s| s.parse().map_err(|e| format!("{e}"))),
        "number too large for `u16` (0 to 65535)"
    );
    assert_eq!(
        failure::<i8>("-129", &|s| s.parse().map_err(|e| format!("{e}"))),
        "number too small for `i8` (-128 to 127)"
    );
    // The converter reads a narrower type, so the limits of u32 would mislead.
    let standard = "256".parse::<u8>().unwrap_err().to_string();
    assert_eq!(
        failure::<u32>("256", &|s| s
            .parse::<u8>()
            .map(u32::from)
            .map_err(|e| e.to_string())),
        standard
    );
    // This number fits neither type, so naming u32 is correct.
    assert_eq!(
        failure::<u32>("4294967296", &|s| s
            .parse::<u8>()
            .map(u32::from)
            .map_err(|e| e.to_string())),
        "number too large for `u32` (0 to 4294967295)"
    );
    // The author's own words, other causes and other types stay as they are.
    assert_eq!(
        failure::<u8>("256", &|_| Err("pick a smaller number".into())),
        "pick a smaller number"
    );
    assert_eq!(
        failure::<u8>("x", &|s| s.parse().map_err(|e| format!("{e}"))),
        "x".parse::<u8>().unwrap_err().to_string()
    );
    assert_eq!(
        failure::<String>("256", &|s| s
            .parse::<u8>()
            .map(|n| n.to_string())
            .map_err(|e| e.to_string())),
        standard
    );
}

#[test]
fn fallible_transform_overflow_returns_structured_token_range() {
    let source = "1 + 2147483648";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("one past i32::MAX must be a conversion error, not a panic or default");

    let first = first_error(&errors);
    assert!(
        matches!(first.reason, ParseErrorReason::ConversionFailed(_)),
        "overflow should be a structured conversion failure: {first:?}"
    );
    assert_eq!(first.byte_span(), 4..14);
    let span = first.source_span(source.as_bytes());
    assert_eq!((span.start.line, span.start.column), (1, 5));
    assert_eq!((span.end.line, span.end.column), (1, 15));
    assert!(
        first
            .to_string()
            .contains("number too large for `i32` (-2147483648 to 2147483647)"),
        "conversion diagnostic should preserve the parse failure text: {first}"
    );
}

#[test]
fn fallible_transform_very_long_digit_token_returns_structured_error() {
    let source = "999999999999999999999999999999999999";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("very long digit token must fail conversion without panicking");

    assert_eq!(first_error(&errors).byte_span(), 0..source.len());
}

#[test]
fn fallible_transform_document_ast_matches_parse_facts() {
    let source = "1 + 2147483648";
    let parse_errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("parse must report the conversion failure");
    let document = adze_example::typed_ast_contract::grammar::parse_document(source)
        .expect("document parse should retain syntax even when AST conversion fails");
    let ast_errors = document
        .ast::<adze_example::typed_ast_contract::grammar::Expr>()
        .expect_err("document AST projection must report the same conversion failure");

    let from_parse = first_error(&parse_errors);
    let from_document = first_error(&ast_errors);
    assert_eq!(from_parse.byte_span(), from_document.byte_span());
    assert_eq!(from_parse.to_string(), from_document.to_string());
}

#[test]
fn fallible_transform_struct_field_valid_utf8_label_parses() {
    use adze_example::fallible_transforms::Unit;
    use adze_example::fallible_transforms::grammar::Measurement;

    let parsed = adze_example::fallible_transforms::grammar::parse("λ 12 mm")
        .expect("valid measurement should parse");
    assert_eq!(
        parsed,
        Measurement {
            label: "λ".to_string(),
            value: 12,
            unit: Unit::Millimetres,
        }
    );
}

#[test]
fn fallible_transform_struct_field_overflow_reports_utf8_adjacent_token_range() {
    // λ occupies bytes 0..2, so the digit token starts at byte 3 even
    // though it is the fourth byte-column position in the source line.
    let source = "λ 2147483648 mm";
    let errors = adze_example::fallible_transforms::grammar::parse(source)
        .expect_err("struct-field numeric overflow must be structured");

    let first = first_error(&errors);
    assert!(
        matches!(first.reason, ParseErrorReason::ConversionFailed(_)),
        "overflow should be a conversion failure: {first:?}"
    );
    assert_eq!(first.byte_span(), 3..13);
    let span = first.source_span(source.as_bytes());
    assert_eq!((span.start.line, span.start.column), (1, 4));
    assert_eq!((span.end.line, span.end.column), (1, 14));
}

#[test]
fn fallible_transform_custom_conversion_error_text_is_preserved() {
    let source = "λ 12 zz";
    let errors = adze_example::fallible_transforms::grammar::parse(source)
        .expect_err("unknown unit must fail through the custom conversion");

    let first = first_error(&errors);
    let ParseErrorReason::ConversionFailed(message) = &first.reason else {
        panic!("custom failure should be a conversion failure: {first:?}");
    };
    assert!(
        message.contains("unknown unit `zz`"),
        "custom conversion text should be preserved: {message}"
    );
    assert_eq!(first.byte_span(), 6..8);
}

#[test]
fn fallible_transform_node_targeted_extraction_matches_parse_facts() {
    let source = "1 + 2147483648";
    let parse_errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("parse must report the conversion failure");
    let document = adze_example::typed_ast_contract::grammar::parse_document(source)
        .expect("document parse should retain syntax even when AST conversion fails");
    let root_id = document.tree().root().node_id();
    let node_errors = document
        .ast_from_node::<adze_example::typed_ast_contract::grammar::Expr>(root_id)
        .expect_err("node-targeted extraction must report the same conversion failure");

    let from_parse = first_error(&parse_errors);
    let from_node = first_error(&node_errors);
    assert_eq!(from_parse.byte_span(), from_node.byte_span());
    assert_eq!(from_parse.to_string(), from_node.to_string());
}

#[test]
fn with_try_leaf_missing_transform_is_structured_error() {
    use adze::{Extract, WithTryLeaf};

    let error = <WithTryLeaf<i32> as Extract<i32>>::try_extract(None, b"", 7, None)
        .expect_err("missing try_transform must be structured, not a panic");
    assert_eq!(error.byte_span(), 7..7);
    let ParseErrorReason::ConversionFailed(message) = &error.reason else {
        panic!("missing transform should be a conversion failure: {error:?}");
    };
    assert!(
        message.contains("no try_transform function provided"),
        "missing-transform message should name the cause: {message}"
    );
}

#[test]
fn with_try_leaf_long_conversion_message_is_bounded() {
    use adze::{Extract, WithTryLeaf};

    let leaf_fn = |_: &str| -> Result<i32, String> { Err("x".repeat(1000)) };
    let error = <WithTryLeaf<i32> as Extract<i32>>::try_extract(None, b"", 0, Some(&leaf_fn))
        .expect_err("conversion failure should be structured");
    let ParseErrorReason::ConversionFailed(message) = &error.reason else {
        panic!("long failure should be a conversion failure: {error:?}");
    };
    assert!(
        message.len() <= 256,
        "conversion message must be bounded, got {} bytes",
        message.len()
    );
    assert!(message.ends_with("..."), "truncation should be marked");
}

#[test]
fn fallible_transform_arithmetic_overflow_is_not_silently_zero() {
    let errors = adze_example::arithmetic::grammar::parse("2147483648")
        .expect_err("arithmetic overflow must not silently become Number(0)");

    assert_eq!(first_error(&errors).byte_span(), 0..10);
}

#[cfg(feature = "pure-rust")]
#[test]
fn with_try_leaf_invalid_present_node_bytes_fail_without_calling_converter() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use adze::errors::ParseErrorReason;
    use adze::{Extract, WithTryLeaf};

    // Node spans bytes 1..3, which hold 0xFF bytes that are never valid
    // UTF-8, so there is no decodable leaf text for a present node.
    let source = b"a\xff\xffz";
    let node = adze::pure_parser::ParsedNode::builder(1, vec![], 1, 3).build();

    // 'static counter: WithTryLeaf::LeafFn is `dyn Fn...` ('static).
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    CALLS.store(0, Ordering::SeqCst);
    // Empty-accepting converter: succeeds even on "". Before the fix,
    // undecodable bytes were coerced to "" and this converter succeeded.
    let leaf_fn = |_: &str| -> Result<String, String> {
        CALLS.fetch_add(1, Ordering::SeqCst);
        Ok(String::new())
    };

    let error = <WithTryLeaf<String> as Extract<String>>::try_extract(
        Some(&node),
        source,
        0,
        Some(&leaf_fn),
    )
    .expect_err("invalid present-node text must be a structured failure");
    assert_eq!(error.byte_span(), 1..3);
    assert!(
        matches!(error.reason, ParseErrorReason::ConversionFailed(_)),
        "invalid leaf text must be ConversionFailed, got: {error:?}"
    );
    assert_eq!(
        CALLS.load(Ordering::SeqCst),
        0,
        "converter must not be invoked for undecodable leaf text"
    );
}

#[test]
fn unit_item_conversions_preserve_token_text_spans_and_counts() {
    use adze_example::fallible_transforms::units;
    use std::sync::atomic::Ordering::SeqCst;
    // This test is the only consumer of the counted grammar in this process.
    let take_calls = || {
        (
            units::VERB_CALLS.swap(0, SeqCst),
            units::QUESTION_CALLS.swap(0, SeqCst),
        )
    };
    let good = units::Command {
        verb: units::Verb,
        mark: units::Mark::Bang,
    };
    assert_eq!(units::parse("go!").unwrap(), good);
    assert_eq!(take_calls(), (1, 0));
    for (source, span, message, expected_calls) in [
        ("stop!", 0..4, "unknown verb stop", (1, 0)),
        ("go?", 2..3, "forbidden mark ?", (1, 1)),
    ] {
        let check = |errors: Vec<ParseError>| {
            assert_eq!(take_calls(), expected_calls);
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert_eq!(errors[0].byte_span(), span);
            assert!(
                matches!(&errors[0].reason, ParseErrorReason::ConversionFailed(s) if s == message),
                "{errors:?}"
            );
        };
        check(units::parse(source).unwrap_err());
        let document = units::parse_document(source).unwrap();
        assert_eq!(document.outcome(), adze::document::ParseOutcome::Complete);
        assert_eq!(take_calls(), (0, 0));
        check(document.ast::<units::Command>().unwrap_err());
    }
}

// #1086 needs real proc-macro spans. Expanding tokens to a string cannot
// tell whether the user's type and function still resolve at the call site.
#[test]
fn fallible_extraction_resolves_user_type_and_function() {
    use adze_example::fallible_transforms::{WithLeaf, hygiene};

    let expected = hygiene::Entry {
        name: WithLeaf("item".to_owned()),
        count: 42,
    };
    assert_eq!(hygiene::parse("item1").unwrap(), expected);
    let document = hygiene::parse_document("item1").unwrap();
    assert_eq!(document.ast::<hygiene::Entry>().unwrap(), expected);

    let errors = hygiene::parse("item256").unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].byte_span(), 4..7);
    assert!(matches!(
        errors[0].reason,
        ParseErrorReason::ConversionFailed(_)
    ));
}
