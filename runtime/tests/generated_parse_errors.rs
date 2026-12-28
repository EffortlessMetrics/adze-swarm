use adze::errors::ParseErrorReason;
use std::collections::HashSet;
use std::ops::Range;

#[test]
fn generated_typed_parser_bad_token_reports_source_span() {
    let source = "1 + @";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("invalid token must fail through the generated typed parser");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    assert_eq!(
        first.byte_span(),
        4..5,
        "bad token span should point at the invalid `@` byte"
    );

    let span = first.source_span(source.as_bytes());
    assert_eq!(span.start.line, 1);
    assert_eq!(span.start.column, 5);
    assert_eq!(span.end.line, 1);
    assert_eq!(span.end.column, 6);

    assert!(
        matches!(first.reason, ParseErrorReason::UnexpectedToken(_)),
        "bad generated-parser input should report an unexpected token: {:?}",
        first
    );

    let rendered = first.display_with_source(source).to_string();
    assert!(
        rendered.contains("unexpected token \"@\""),
        "rendered diagnostic should name the offending source byte: {rendered}"
    );
    assert!(
        !rendered.contains("unexpected token \"end\""),
        "non-EOF bad-token diagnostic should not present the invalid byte as EOF: {rendered}"
    );
    assert!(
        rendered.contains("bytes 4..5"),
        "rendered diagnostic should include byte span: {rendered}"
    );
    assert!(
        rendered.contains(source),
        "rendered diagnostic should include source excerpt: {rendered}"
    );
    assert!(
        rendered.contains("    ^"),
        "rendered diagnostic should place a caret under the invalid token: {rendered}"
    );
}

#[test]
fn generated_typed_parser_multibyte_bad_token_reports_utf8_byte_span() {
    let source = "1 + λ";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("invalid multibyte token must fail through the generated typed parser");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    assert_eq!(
        first.byte_span(),
        4..6,
        "bad token span should cover the full UTF-8 byte width"
    );

    let span = first.source_span(source.as_bytes());
    assert_eq!(span.start.line, 1);
    assert_eq!(span.start.column, 5);
    assert_eq!(span.end.line, 1);
    assert_eq!(span.end.column, 7);

    let rendered = first.display_with_source(source).to_string();
    // λ spans two UTF-8 bytes but occupies one terminal cell.
    assert_eq!(rendered.lines().last(), Some("    ^"), "{rendered}");
    assert!(
        rendered.contains("bytes 4..6"),
        "rendered diagnostic should include full UTF-8 byte span: {rendered}"
    );
    assert!(
        rendered.contains("unexpected token \"λ\""),
        "rendered diagnostic should name the invalid UTF-8 scalar: {rendered}"
    );
    assert!(
        !rendered.contains("unexpected token \"end\""),
        "rendered diagnostic should not present a non-EOF UTF-8 scalar as EOF: {rendered}"
    );
}

#[test]
fn generated_typed_parser_unexpected_eof_reports_zero_width_source_span() {
    let source = "1 +";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("truncated expression must fail through the generated typed parser");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    assert_eq!(
        first.byte_span(),
        source.len()..source.len(),
        "unexpected EOF should point at the end-of-input insertion point"
    );

    let span = first.source_span(source.as_bytes());
    assert_eq!(span.start.line, 1);
    assert_eq!(span.start.column, source.len() + 1);
    assert_eq!(span.end.line, 1);
    assert_eq!(span.end.column, source.len() + 1);

    let rendered = first.display_with_source(source).to_string();
    assert!(
        rendered.contains("unexpected end of input"),
        "true EOF diagnostic should name end of input, not a token: {rendered}"
    );
    assert!(
        !rendered.contains("unexpected token \"end\""),
        "true EOF diagnostic should not leak the internal EOF symbol name as a token: {rendered}"
    );
    assert!(
        rendered.contains("bytes 3..3"),
        "rendered diagnostic should include zero-width byte span: {rendered}"
    );
    assert!(
        rendered.contains("   ^"),
        "rendered diagnostic should place a caret at EOF: {rendered}"
    );
}

#[test]
fn generated_typed_parser_unexpected_eof_after_newline_reports_file_boundary_location() {
    let source = "1 +\n";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("truncated expression at file boundary must fail");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    assert_eq!(
        first.byte_span(),
        source.len()..source.len(),
        "unexpected EOF after a trailing newline should point at end-of-input"
    );

    let span = first.source_span(source.as_bytes());
    assert_eq!(span.start.line, 2);
    assert_eq!(span.start.column, 1);
    assert_eq!(span.end.line, 2);
    assert_eq!(span.end.column, 1);

    let rendered = first.display_with_source(source).to_string();
    assert!(
        rendered.contains("at 2:1 (bytes 4..4)"),
        "rendered diagnostic should include file-boundary line/column and byte span: {rendered}"
    );
}

#[test]
fn generated_typed_parser_unexpected_eof_lists_expected_tokens() {
    let source = "1 +";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("truncated expression must fail through the generated typed parser");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    assert!(
        matches!(first.reason, ParseErrorReason::UnexpectedEof),
        "truncated generated-parser input should report the explicit EOF reason, got: {:?}",
        first.reason
    );

    let message = first.to_string();
    assert!(
        message.contains("unexpected end of input"),
        "EOF diagnostic should name end of input: {message}"
    );
    assert!(
        message.contains("expected one of:"),
        "unexpected-token detail should include normalized expected tokens: {message}"
    );
    assert!(
        message.contains("number"),
        "expected-token detail should use generated token names, not raw ids: {message}"
    );
    assert!(
        !message.contains("SymbolId") && !message.contains("symbol ") && !message.contains("_4"),
        "expected-token detail should not expose raw symbol ids or extra-token internals: {message}"
    );

    let rendered = first.display_with_source(source).to_string();
    assert!(
        rendered.contains("expected one of:"),
        "rendered diagnostic should include expected-token context: {rendered}"
    );
    assert!(
        rendered.contains("number"),
        "rendered diagnostic should include the expected token name: {rendered}"
    );
}

/// #875: rendered diagnostics are user-visible output, so lock them with
/// snapshots on both surfaces (`ParseError` from `parse()` and
/// `ParseDiagnostic` from `parse_document()`). The two renderings use
/// different reason text today; the snapshots pin each surface, and the
/// assertions below pin agreement on the shared facts: byte span and
/// caret placement.
#[test]
fn rendered_diagnostic_snapshots_agree_on_span_and_caret() {
    let cases: [(&str, &str); 4] = [
        ("bad_token", "1 + @"),
        ("eof", "1 +"),
        ("utf8_bad_token", "1 + λ"),
        ("multiline_bad_token", "1 +\n@"),
    ];

    for (name, source) in cases {
        let errors = adze_example::typed_ast_contract::grammar::parse(source)
            .expect_err("invalid input must fail through the generated typed parser");
        let first = errors
            .first()
            .expect("generated parser should return at least one parse error");
        let rendered_error = first.display_with_source(source).to_string();
        insta::assert_snapshot!(
            format!("rendered_diagnostic_{name}_parse_error"),
            rendered_error
        );

        let document = adze_example::typed_ast_contract::grammar::parse_document(source)
            .expect("document parse should return partial parse facts");
        let diagnostic = document
            .diagnostics()
            .first()
            .expect("document should carry at least one diagnostic");
        let rendered_diagnostic = diagnostic.display_with_source(source).to_string();
        insta::assert_snapshot!(
            format!("rendered_diagnostic_{name}_document"),
            rendered_diagnostic
        );

        assert_eq!(
            first.byte_span(),
            diagnostic.byte_span(),
            "{name}: parse() and parse_document() should agree on the byte span"
        );
        let caret_line = |rendered: &str| {
            rendered
                .lines()
                .find(|line| line.trim_start().starts_with('^'))
                .unwrap_or_else(|| panic!("{name}: rendered diagnostic needs a caret line"))
                .to_string()
        };
        assert_eq!(
            caret_line(&rendered_error),
            caret_line(&rendered_diagnostic),
            "{name}: both surfaces should place the caret identically"
        );
    }
}

#[test]
fn test_document_ast_extraction_when_truncated_input_reports_unexpected_eof() {
    let source = "if";
    let document = adze_example::words::grammar::parse_document(source)
        .expect("document parse should return partial parse facts");
    let errors = document
        .ast::<adze_example::words::grammar::Words>()
        .expect_err("typed AST extraction should reject diagnostic documents");
    let first = errors
        .first()
        .expect("extraction should return at least one parse error");
    assert!(
        matches!(first.reason, ParseErrorReason::UnexpectedEof),
        "document extraction for truncated input should report the explicit EOF reason, got: {:?}",
        first.reason
    );
}

#[test]
fn generated_typed_parser_multiline_bad_token_reports_line_column_and_excerpt() {
    let source = "1 +\n@";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("multiline invalid token must fail through the generated typed parser");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    assert_eq!(
        first.byte_span(),
        4..5,
        "bad token span should point at the invalid token on the second line"
    );

    let span = first.source_span(source.as_bytes());
    assert_eq!(span.start.line, 2);
    assert_eq!(span.start.column, 1);
    assert_eq!(span.end.line, 2);
    assert_eq!(span.end.column, 2);

    let rendered = first.display_with_source(source).to_string();
    assert!(
        rendered.contains("at 2:1 (bytes 4..5)"),
        "rendered diagnostic should include second-line location and byte span: {rendered}"
    );
    assert!(
        rendered.contains("unexpected token \"@\""),
        "rendered diagnostic should name the invalid token on the second line: {rendered}"
    );
    assert!(
        !rendered.contains("unexpected token \"end\""),
        "rendered diagnostic should not present a non-EOF second-line token as EOF: {rendered}"
    );
    assert!(
        rendered.contains("@\n^"),
        "rendered diagnostic should include the second source line and caret: {rendered}"
    );
}

/// Canary: the public diagnostic contract for generated typed-parser errors
/// should not change when the GLR feature is enabled for the runtime crate.
///
/// The product-proof lane runs this exact test under both `pure-rust` and
/// `pure-rust,glr`. Keeping fixed byte spans, line/column positions, expected
/// token names, and rendered byte ranges here gives us a narrow LR/GLR
/// feature-parity receipt without claiming full parse-error stabilization.
#[test]
fn generated_typed_parser_error_contract_is_feature_stable() {
    struct Case {
        label: &'static str,
        source: &'static str,
        byte_span: Range<usize>,
        start_line: usize,
        start_column: usize,
        end_line: usize,
        end_column: usize,
        rendered_token: &'static str,
        rendered_end_allowed: bool,
    }

    let cases = [
        Case {
            label: "unexpected EOF",
            source: "1 +",
            byte_span: 3..3,
            start_line: 1,
            start_column: 4,
            end_line: 1,
            end_column: 4,
            rendered_token: "end of input",
            rendered_end_allowed: true,
        },
        Case {
            label: "invalid ASCII token",
            source: "1 + @",
            byte_span: 4..5,
            start_line: 1,
            start_column: 5,
            end_line: 1,
            end_column: 6,
            rendered_token: "@",
            rendered_end_allowed: false,
        },
        Case {
            label: "invalid UTF-8 scalar",
            source: "1 + λ",
            byte_span: 4..6,
            start_line: 1,
            start_column: 5,
            end_line: 1,
            end_column: 7,
            rendered_token: "λ",
            rendered_end_allowed: false,
        },
    ];

    for case in cases {
        let errors = match adze_example::typed_ast_contract::grammar::parse(case.source) {
            Ok(ast) => panic!("{} unexpectedly parsed as {ast:?}", case.label),
            Err(errors) => errors,
        };

        let first = errors
            .first()
            .unwrap_or_else(|| panic!("{} should produce at least one parse error", case.label));

        assert_eq!(
            first.byte_span(),
            case.byte_span,
            "{} should keep its public byte-span contract",
            case.label
        );

        let span = first.source_span(case.source.as_bytes());
        assert_eq!(span.start.line, case.start_line, "{}", case.label);
        assert_eq!(span.start.column, case.start_column, "{}", case.label);
        assert_eq!(span.end.line, case.end_line, "{}", case.label);
        assert_eq!(span.end.column, case.end_column, "{}", case.label);

        assert!(
            !first.expected.is_empty(),
            "{} should expose structured expected-token names",
            case.label
        );
        assert!(
            first.expected.iter().any(|token| token == "number"),
            "{} should keep the arithmetic digit token in expected names: {:?}",
            case.label,
            first.expected
        );
        for token in &first.expected {
            assert!(
                !token.contains("SymbolId")
                    && !token.contains("symbol ")
                    && !token.starts_with('_'),
                "{} should expose human-readable expected names, got {token}",
                case.label
            );
        }

        let rendered = first.display_with_source(case.source).to_string();
        let expected_byte_range = format!("bytes {}..{}", case.byte_span.start, case.byte_span.end);
        assert!(
            rendered.contains(&expected_byte_range),
            "{} should render byte range {expected_byte_range}: {rendered}",
            case.label
        );
        let expected_token = if case.rendered_end_allowed {
            format!("unexpected {}", case.rendered_token)
        } else {
            format!("unexpected token {:?}", case.rendered_token)
        };
        assert!(
            rendered.contains(&expected_token),
            "{} should render the structured offending token {expected_token}: {rendered}",
            case.label
        );
        assert!(
            case.rendered_end_allowed || !rendered.contains("unexpected token \"end\""),
            "{} should not render non-EOF input as EOF: {rendered}",
            case.label
        );
    }
}

/// Canary: the public diagnostic contract should also hold for the generated
/// precedence arithmetic example, not only the smaller `typed_ast_contract`
/// grammar used by the stable README canary.
///
/// The product-proof lane runs this exact test under both `pure-rust` and
/// `pure-rust,glr`, giving us a second generated arithmetic grammar shape before
/// promoting structured parse errors beyond Stabilizing.
#[test]
fn generated_precedence_arithmetic_parser_error_contract_is_feature_stable() {
    struct Case {
        label: &'static str,
        source: &'static str,
        byte_span: Range<usize>,
        start_line: usize,
        start_column: usize,
        end_line: usize,
        end_column: usize,
    }

    let cases = [
        Case {
            label: "unexpected EOF after precedence operator",
            source: "1 -",
            byte_span: 3..3,
            start_line: 1,
            start_column: 4,
            end_line: 1,
            end_column: 4,
        },
        Case {
            label: "invalid ASCII token after precedence operator",
            source: "1 - @",
            byte_span: 4..5,
            start_line: 1,
            start_column: 5,
            end_line: 1,
            end_column: 6,
        },
        Case {
            label: "invalid UTF-8 scalar after precedence operator",
            source: "1 - λ",
            byte_span: 4..6,
            start_line: 1,
            start_column: 5,
            end_line: 1,
            end_column: 7,
        },
    ];

    for case in cases {
        let errors = match adze_example::arithmetic::grammar::parse(case.source) {
            Ok(ast) => panic!("{} unexpectedly parsed as {ast:?}", case.label),
            Err(errors) => errors,
        };

        let first = errors
            .first()
            .unwrap_or_else(|| panic!("{} should produce at least one parse error", case.label));

        assert_eq!(
            first.byte_span(),
            case.byte_span,
            "{} should keep its public byte-span contract",
            case.label
        );

        let span = first.source_span(case.source.as_bytes());
        assert_eq!(span.start.line, case.start_line, "{}", case.label);
        assert_eq!(span.start.column, case.start_column, "{}", case.label);
        assert_eq!(span.end.line, case.end_line, "{}", case.label);
        assert_eq!(span.end.column, case.end_column, "{}", case.label);

        assert!(
            !first.expected.is_empty(),
            "{} should expose structured expected-token names",
            case.label
        );
        assert!(
            first.expected.iter().any(|token| token == "number"),
            "{} should keep the arithmetic digit token in expected names: {:?}",
            case.label,
            first.expected
        );
        for token in &first.expected {
            assert!(
                !token.contains("SymbolId")
                    && !token.contains("symbol ")
                    && !token.starts_with('_'),
                "{} should expose human-readable expected names, got {token}",
                case.label
            );
        }

        let rendered = first.display_with_source(case.source).to_string();
        let expected_byte_range = format!("bytes {}..{}", case.byte_span.start, case.byte_span.end);
        assert!(
            rendered.contains(&expected_byte_range),
            "{} should render byte range {expected_byte_range}: {rendered}",
            case.label
        );
    }
}

/// Canary: generated-parser diagnostics should stay useful for the fielded
/// precedence grammar that backs the typed CST and native document edge
/// canaries.
///
/// This catches regressions where precedence operator inlining or FIELD metadata
/// preservation keeps the successful parse path working but loses human-readable
/// expected-token diagnostics on bad input. The product-proof lane runs this
/// exact test under both `pure-rust` and `pure-rust,glr`.
#[test]
fn generated_fielded_precedence_parser_error_contract_is_feature_stable() {
    use adze_example::fielded_precedence_typed_cst_contract::grammar;

    grammar::parse("1+2*3").expect("fielded precedence grammar should accept valid input");

    struct Case {
        label: &'static str,
        source: &'static str,
        byte_span: Range<usize>,
        start_line: usize,
        start_column: usize,
        end_line: usize,
        end_column: usize,
        expected: &'static [&'static str],
    }

    let cases = [
        Case {
            label: "unexpected EOF after fielded add operator",
            source: "1+",
            byte_span: 2..2,
            start_line: 1,
            start_column: 3,
            end_line: 1,
            end_column: 3,
            expected: &["number"],
        },
        Case {
            label: "invalid ASCII token after fielded add operator",
            source: "1+@",
            byte_span: 2..3,
            start_line: 1,
            start_column: 3,
            end_line: 1,
            end_column: 4,
            expected: &["number"],
        },
        Case {
            label: "invalid UTF-8 scalar after fielded multiply operator",
            source: "1*λ",
            byte_span: 2..4,
            start_line: 1,
            start_column: 3,
            end_line: 1,
            end_column: 5,
            expected: &["number"],
        },
        Case {
            label: "multiline invalid token after fielded add operator",
            source: "1+\n@",
            byte_span: 3..4,
            start_line: 2,
            start_column: 1,
            end_line: 2,
            end_column: 2,
            expected: &["number"],
        },
    ];

    for case in cases {
        let errors = match grammar::parse(case.source) {
            Ok(ast) => panic!("{} unexpectedly parsed as {ast:?}", case.label),
            Err(errors) => errors,
        };

        let first = errors
            .first()
            .unwrap_or_else(|| panic!("{} should produce at least one parse error", case.label));

        assert_eq!(
            first.byte_span(),
            case.byte_span,
            "{} should keep its public byte-span contract",
            case.label
        );

        let span = first.source_span(case.source.as_bytes());
        assert_eq!(span.start.line, case.start_line, "{}", case.label);
        assert_eq!(span.start.column, case.start_column, "{}", case.label);
        assert_eq!(span.end.line, case.end_line, "{}", case.label);
        assert_eq!(span.end.column, case.end_column, "{}", case.label);

        assert_eq!(
            first.expected,
            case.expected
                .iter()
                .map(|token| (*token).to_string())
                .collect::<Vec<_>>(),
            "{} should expose human-readable expectations by name",
            case.label
        );
        for token in &first.expected {
            assert!(
                !token.contains("SymbolId")
                    && !token.contains("symbol ")
                    && !token.starts_with('_'),
                "{} should expose human-readable expected names, got {token}",
                case.label
            );
        }

        let rendered = first.display_with_source(case.source).to_string();
        let expected_byte_range = format!("bytes {}..{}", case.byte_span.start, case.byte_span.end);
        assert!(
            rendered.contains(&expected_byte_range),
            "{} should render byte range {expected_byte_range}: {rendered}",
            case.label
        );
        assert!(
            rendered.contains(&format!("expected one of: {}", case.expected.join(", "))),
            "{} should render the expected-token set: {rendered}",
            case.label
        );
    }
}

// ============================================================================
// Structured expected-token field tests
// ============================================================================

#[test]
fn generated_typed_parser_unexpected_eof_expected_field_is_populated() {
    let source = "1 +";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("truncated expression must fail through the generated typed parser");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    // The structured `expected` field should contain meaningful token names
    assert!(
        !first.expected.is_empty(),
        "expected field should be populated for unexpected EOF, got: {:?}",
        first.expected
    );

    // Token names should be human-readable, not raw IDs
    for name in &first.expected {
        assert!(
            !name.contains("SymbolId"),
            "expected token names should not contain raw SymbolId, got: {name}"
        );
        assert!(
            !name.contains("symbol "),
            "expected token names should not contain 'symbol ' prefix, got: {name}"
        );
    }
}

#[test]
fn generated_typed_parser_unexpected_eof_expected_field_sorted_and_deduped() {
    let source = "1 +";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("truncated expression must fail through the generated typed parser");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    // The expected list should be sorted
    let mut sorted = first.expected.clone();
    sorted.sort();
    assert_eq!(
        first.expected, sorted,
        "expected field should be sorted: {:?}",
        first.expected
    );

    // The expected list should be deduplicated
    let mut deduped = first.expected.clone();
    deduped.dedup();
    assert_eq!(
        first.expected.len(),
        deduped.len(),
        "expected field should not contain duplicates: {:?}",
        first.expected
    );
}

#[test]
fn generated_typed_parser_bad_token_expected_field_is_populated() {
    let source = "1 + @";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("invalid token must fail through the generated typed parser");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    // Even for bad tokens, the expected field should be populated with what
    // the parser expected at that position.
    assert!(
        !first.expected.is_empty(),
        "expected field should be populated for bad token, got: {:?}",
        first.expected
    );

    // Token names should be human-readable
    for name in &first.expected {
        assert!(
            !name.contains("SymbolId"),
            "expected token names should not contain raw SymbolId, got: {name}"
        );
    }
}

#[test]
fn test_expected_field_when_eof_contains_number_name() {
    let source = "1 +";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("truncated expression must fail through the generated typed parser");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    // For the arithmetic grammar, EOF at this position should expect a number.
    assert!(
        first.expected.iter().any(|t| t == "number"),
        "expected tokens should include a digit pattern for arithmetic expression: {:?}",
        first.expected
    );
}

#[test]
fn generated_typed_parser_bad_inputs_return_errors_without_panicking() {
    let cases = [
        ("empty input", ""),
        ("whitespace only", "   "),
        ("trailing operator", "1 +"),
        ("invalid ascii token", "1 + @"),
        ("invalid utf8 scalar", "1 + λ"),
        ("multiline invalid token", "1 +\n@"),
    ];

    for (label, source) in cases {
        let parsed =
            std::panic::catch_unwind(|| adze_example::typed_ast_contract::grammar::parse(source));

        let errors = match parsed {
            Ok(Err(errors)) => errors,
            Ok(Ok(ast)) => panic!("generated parser unexpectedly accepted {label}: {ast:?}"),
            Err(_) => panic!("generated parser panicked for {label}"),
        };

        assert!(
            !errors.is_empty(),
            "generated parser should return at least one structured error for {label}"
        );
    }
}

#[test]
fn generated_parser_multi_error_diagnostics_are_ordered() {
    struct Case {
        label: &'static str,
        source: &'static str,
        parse: fn(&str) -> Result<(), Vec<adze::errors::ParseError>>,
    }

    let cases = [
        Case {
            label: "typed AST contract repeated bad tokens",
            source: "@ + @",
            parse: |source| {
                adze_example::typed_ast_contract::grammar::parse(source)
                    .map(|_: adze_example::typed_ast_contract::grammar::Expr| ())
            },
        },
        Case {
            // A garbled tail such as `+@+@` is one mistake; these are two.
            label: "fielded precedence separate bad tokens",
            source: "1+@2+@3",
            parse: |source| {
                adze_example::fielded_precedence_typed_cst_contract::grammar::parse(source)
                    .map(|_: adze_example::fielded_precedence_typed_cst_contract::grammar::Expr| ())
            },
        },
        Case {
            label: "object-like repeated structural errors",
            source: "{ name 1\n other nope",
            parse: |source| {
                adze_example::object_like_contract::grammar::parse(source)
                    .map(|_: adze_example::object_like_contract::grammar::Object| ())
            },
        },
    ];

    for case in cases {
        let errors = match (case.parse)(case.source) {
            Ok(()) => panic!("{} should fail", case.label),
            Err(errors) => errors,
        };
        assert!(
            errors.len() > 1,
            "{} should exercise a multi-error diagnostic vector, got {:?}",
            case.label,
            errors
        );

        for pair in errors.windows(2) {
            let previous = &pair[0];
            let next = &pair[1];
            assert!(
                (previous.start, previous.end) <= (next.start, next.end),
                "{} diagnostics should be ordered by byte span, got {:?} before {:?}",
                case.label,
                previous.byte_span(),
                next.byte_span()
            );
        }
    }
}

// SPEC0005 permits different diagnostic richness across engines. Preserve
// repeated deterministic recovery and exact streaming hard-failure facts without
// borrowing another engine's diagnostics (#1030/#1238).
#[test]
fn generated_parser_multi_error_diagnostics_are_not_duplicated() {
    use adze::__private::EngineDispatch;
    use adze::document::{AdzeDocument, ParseOutcome};

    struct Case {
        label: &'static str,
        source: &'static str,
        clean_source: &'static str,
        parse: fn(&str) -> Result<(), Vec<adze::errors::ParseError>>,
        document: fn(&str) -> Result<AdzeDocument, Vec<adze::errors::ParseError>>,
        language: fn() -> &'static adze::pure_parser::TSLanguage,
        route: EngineDispatch,
        first_span: Range<usize>,
        first_found: &'static str,
        first_expected: &'static str,
    }

    let cases = [
        Case {
            label: "typed AST contract repeated bad tokens",
            source: "@ + @",
            clean_source: "1 + 2",
            parse: |source| {
                adze_example::typed_ast_contract::grammar::parse(source)
                    .map(|_: adze_example::typed_ast_contract::grammar::Expr| ())
            },
            document: adze_example::typed_ast_contract::grammar::parse_document,
            language: adze_example::typed_ast_contract::grammar::language,
            route: EngineDispatch::DeterministicLr,
            first_span: 0..1,
            first_found: "@",
            first_expected: "number",
        },
        Case {
            label: "CSV repeated delimiter errors",
            source: ", ,",
            clean_source: "alpha, beta",
            parse: |source| {
                adze_example::csv_list::grammar::parse(source)
                    .map(|_: adze_example::csv_list::grammar::CsvList| ())
            },
            document: adze_example::csv_list::grammar::parse_document,
            language: adze_example::csv_list::grammar::language,
            route: EngineDispatch::DeterministicLr,
            first_span: 0..1,
            first_found: ",",
            first_expected: "identifier",
        },
        #[cfg(feature = "glr")]
        Case {
            label: "ambiguous CSV row stops at the first separator",
            source: ", ,",
            clean_source: "alpha, beta",
            parse: |source| adze_example::csv_list::streaming::parse(source).map(|_| ()),
            document: adze_example::csv_list::streaming::parse_document,
            language: adze_example::csv_list::streaming::language,
            route: EngineDispatch::StreamingGlr,
            first_span: 0..1,
            first_found: ",",
            first_expected: "identifier",
        },
        Case {
            label: "object-like repeated structural errors",
            // Tokens in a row that cannot be used are one mistake. Here a name
            // was read between the two.
            source: "{ 5 name: other }",
            clean_source: "{ name: 1 }",
            parse: |source| {
                adze_example::object_like_contract::grammar::parse(source)
                    .map(|_: adze_example::object_like_contract::grammar::Object| ())
            },
            document: adze_example::object_like_contract::grammar::parse_document,
            language: adze_example::object_like_contract::grammar::language,
            route: EngineDispatch::DeterministicLr,
            first_span: 2..3,
            first_found: "5",
            first_expected: "identifier",
        },
    ];

    for case in cases {
        let route = adze::__private::engine_dispatch_for_language((case.language)());
        assert_eq!(route, case.route, "{} selected route", case.label);
        let errors = match (case.parse)(case.source) {
            Ok(()) => panic!("{} should fail", case.label),
            Err(errors) => errors,
        };
        match route {
            EngineDispatch::DeterministicLr => assert!(
                errors.len() > 1,
                "{} should exercise a multi-error diagnostic vector, got {:?}",
                case.label,
                errors
            ),
            EngineDispatch::StreamingGlr => assert_eq!(
                errors.len(),
                1,
                "{} stops at the first native lexer stall",
                case.label
            ),
            other => panic!("{} unexpected route {other:?}", case.label),
        }
        let first = &errors[0];
        assert_eq!(first.byte_span(), case.first_span, "{}", case.label);
        assert!(matches!(first.reason, ParseErrorReason::UnexpectedToken(_)));
        assert_eq!(first.expected, [case.first_expected], "{}", case.label);

        let mut seen = HashSet::new();
        for error in &errors {
            assert!(error.start <= error.end && error.end <= case.source.len());
            assert!(case.source.is_char_boundary(error.start));
            assert!(case.source.is_char_boundary(error.end));
            let key = (
                error.start,
                error.end,
                format!("{:?}", error.reason),
                error.expected.clone(),
            );
            assert!(
                seen.insert(key),
                "{} should not report duplicate diagnostics at the same span with the same reason and expectations",
                case.label
            );
        }

        let document = (case.document)(case.source).expect("bad syntax yields a document");
        // The deterministic parser keeps what it read between the mistakes.
        let outcome = match route {
            EngineDispatch::DeterministicLr => ParseOutcome::Recovered,
            _ => ParseOutcome::Failed,
        };
        assert_eq!(document.outcome(), outcome, "{}", case.label);
        assert_eq!(document.diagnostics().len(), errors.len(), "{}", case.label);
        // Check the exact initial cause. Later delimiter/EOF presentation
        // equivalence is a separate #875 requirement, not proved by this test.
        assert_eq!(
            document.diagnostics()[0].byte_span(),
            case.first_span,
            "{}",
            case.label
        );
        assert_eq!(
            document.diagnostics()[0].expected,
            [case.first_expected],
            "{}",
            case.label
        );
        assert_eq!(
            document.diagnostics()[0].found.as_deref(),
            Some(case.first_found),
            "{}",
            case.label
        );

        (case.parse)(case.clean_source).expect("clean typed parse after failure");
        let clean = (case.document)(case.clean_source).expect("clean document after failure");
        assert_eq!(clean.outcome(), ParseOutcome::Complete, "{}", case.label);
        assert!(clean.diagnostics().is_empty(), "{}", case.label);
    }
}

/// #1030/#875: the streaming GLR driver repairs one failure frontier by
/// inserting every terminal the surviving stack tops accept there. Each
/// inserted terminal becomes an error node at that byte, so a byte-keyed
/// projection used to publish the same span/class/expected diagnostic once
/// per insertion. One frontier must be reported once, in both the typed and
/// the document view, while distinct facts stay reported.
#[cfg(feature = "glr")]
#[test]
fn streaming_recovery_reports_one_failure_per_frontier() {
    use adze::__private::EngineDispatch;
    use adze::document::ParseOutcome;
    use adze_example::streaming_lex_modes::grammar;
    use adze_example::streaming_lex_modes::grammar::Document;

    assert_eq!(
        adze::__private::engine_dispatch_for_language(grammar::language()),
        EngineDispatch::StreamingGlr,
        "fixture must stay on the streaming GLR route"
    );
    grammar::parse("1+2\n").expect("clean control parses");
    assert_eq!(
        grammar::parse_document("1+2\n")
            .expect("clean control document")
            .outcome(),
        ParseOutcome::Complete,
        "clean control must stay Complete"
    );

    // `Document -> Expr "\n"` needs two recovery terminals at the bare EOF
    // (a number to finish `Expr`, then the separator). Both are inserted at
    // the same byte, which is one native failure frontier.
    for (label, source, span) in [
        ("empty input", "", 0..0usize),
        ("truncated operand", "1+", 2..2),
    ] {
        let errors = grammar::parse(source).expect_err("truncated input must fail");
        assert_eq!(errors.len(), 1, "{label}: one frontier, one typed error");
        assert_eq!(errors[0].byte_span(), span, "{label}: byte span");
        assert_eq!(errors[0].expected, ["number"], "{label}: expected names");

        let document = grammar::parse_document(source).expect("recovered document");
        assert_ne!(
            document.outcome(),
            ParseOutcome::Complete,
            "{label}: recovery is not success"
        );
        assert_eq!(
            document.diagnostics().len(),
            errors.len(),
            "{label}: document repeats nothing the typed path does not"
        );
        assert_eq!(
            document.diagnostics()[0].byte_span(),
            span,
            "{label}: document byte span"
        );
        assert_eq!(
            document.diagnostics()[0].expected,
            ["number"],
            "{label}: document expected names"
        );
        assert!(
            document.ast::<Document>().is_err(),
            "{label}: recovered syntax must reject typed extraction"
        );
    }
}

/// Canary: prove that generated parser errors expose structured expected-token
/// names (not opaque IDs) end-to-end.
#[test]
fn expected_token_sets_are_reported() {
    // Use a bare operator — the grammar expects a number first.
    let source = "+";
    let errors = adze_example::typed_ast_contract::grammar::parse(source)
        .expect_err("bare operator must fail");

    let first = errors
        .first()
        .expect("should produce at least one parse error");

    // The `expected` vec must be non-empty and contain human-readable names.
    assert!(
        !first.expected.is_empty(),
        "expected field must be populated, got: {:?}",
        first.expected
    );

    // Every entry must be a readable token name, not an opaque internal ID.
    for name in &first.expected {
        assert!(
            !name.contains("SymbolId") && !name.contains('_'),
            "expected token should be a human-readable name, not an opaque ID: {name}"
        );
    }

    // For the arithmetic grammar, at least one expected token must name the
    // number token — the only terminal that can start an expression.
    assert!(
        first.expected.iter().any(|t| t == "number"),
        "expected tokens should include the number token for the arithmetic grammar: {:?}",
        first.expected
    );
}

/// Canary: generated-parser diagnostic contracts should hold for at least one
/// non-arithmetic grammar shape before structured parse errors can graduate.
///
/// The `words` grammar gives us a small keyword/word grammar that is independent
/// of the arithmetic expression canaries above. The product-proof lane runs this
/// exact test under both `pure-rust` and `pure-rust,glr`.
#[test]
fn generated_words_parser_error_contract_is_feature_stable() {
    struct Case {
        label: &'static str,
        source: &'static str,
        byte_span: Range<usize>,
        start_line: usize,
        start_column: usize,
        end_line: usize,
        end_column: usize,
        expected: &'static [&'static str],
    }

    let cases = [
        Case {
            label: "unexpected EOF before keyword",
            source: "",
            byte_span: 0..0,
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 1,
            expected: &["if"],
        },
        Case {
            label: "invalid ASCII token before keyword",
            source: "123",
            byte_span: 0..3,
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 4,
            expected: &["if"],
        },
        Case {
            label: "invalid UTF-8 scalar before keyword",
            source: "λ",
            byte_span: 0..2,
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 3,
            expected: &["if"],
        },
        Case {
            label: "invalid uppercase word continuation",
            source: "if HELLO",
            byte_span: 3..8,
            start_line: 1,
            start_column: 4,
            end_line: 1,
            end_column: 9,
            expected: &["identifier"],
        },
    ];

    for case in cases {
        let errors = match adze_example::words::grammar::parse(case.source) {
            Ok(ast) => panic!("{} unexpectedly parsed as {ast:?}", case.label),
            Err(errors) => errors,
        };

        let first = errors
            .first()
            .unwrap_or_else(|| panic!("{} should produce at least one parse error", case.label));

        assert_eq!(
            first.byte_span(),
            case.byte_span,
            "{} should keep its public byte-span contract",
            case.label
        );

        let span = first.source_span(case.source.as_bytes());
        assert_eq!(span.start.line, case.start_line, "{}", case.label);
        assert_eq!(span.start.column, case.start_column, "{}", case.label);
        assert_eq!(span.end.line, case.end_line, "{}", case.label);
        assert_eq!(span.end.column, case.end_column, "{}", case.label);

        assert_eq!(
            first.expected,
            case.expected
                .iter()
                .map(|token| (*token).to_string())
                .collect::<Vec<_>>(),
            "{} should expose human-readable expectations by name",
            case.label
        );
        for token in &first.expected {
            assert!(
                !token.contains("SymbolId")
                    && !token.contains("symbol ")
                    && !token.starts_with('_'),
                "{} should expose human-readable expected names, got {token}",
                case.label
            );
        }

        let rendered = first.display_with_source(case.source).to_string();
        let expected_byte_range = format!("bytes {}..{}", case.byte_span.start, case.byte_span.end);
        assert!(
            rendered.contains(&expected_byte_range),
            "{} should render byte range {expected_byte_range}: {rendered}",
            case.label
        );
        assert!(
            rendered.contains(&format!("expected one of: {}", case.expected.join(", "))),
            "{} should render the expected-token set: {rendered}",
            case.label
        );
    }
}

/// Canary: generated-parser diagnostic contracts should hold for a delimited
/// non-empty repeated field, not only single-token and expression grammars.
///
/// The CSV grammar exercises bad inputs around delimiter placement and keeps
/// the expected identifier pattern human-readable through the generated parser.
/// The product-proof lane runs this exact test under both `pure-rust` and
/// `pure-rust,glr`.
#[test]
fn generated_csv_list_parser_error_contract_is_feature_stable() {
    const IDENT_NAME: &str = "identifier";

    struct Case {
        label: &'static str,
        source: &'static str,
        byte_span: Range<usize>,
        start_line: usize,
        start_column: usize,
        end_line: usize,
        end_column: usize,
        expected: &'static [&'static str],
    }

    let cases = [
        Case {
            label: "unexpected EOF before first list item",
            source: "",
            byte_span: 0..0,
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 1,
            expected: &[IDENT_NAME],
        },
        Case {
            label: "leading delimiter before first list item",
            source: ", alpha",
            byte_span: 0..1,
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 2,
            expected: &[IDENT_NAME],
        },
        Case {
            label: "invalid ASCII token before first list item",
            source: "123",
            byte_span: 0..3,
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 4,
            expected: &[IDENT_NAME],
        },
        Case {
            label: "trailing delimiter after complete list",
            source: "alpha,",
            byte_span: 5..6,
            start_line: 1,
            start_column: 6,
            end_line: 1,
            end_column: 7,
            expected: &["end of input"],
        },
    ];

    for case in cases {
        let errors = match adze_example::csv_list::grammar::parse(case.source) {
            Ok(ast) => panic!("{} unexpectedly parsed as {ast:?}", case.label),
            Err(errors) => errors,
        };

        let first = errors
            .first()
            .unwrap_or_else(|| panic!("{} should produce at least one parse error", case.label));

        assert_eq!(
            first.byte_span(),
            case.byte_span,
            "{} should keep its public byte-span contract",
            case.label
        );

        let span = first.source_span(case.source.as_bytes());
        assert_eq!(span.start.line, case.start_line, "{}", case.label);
        assert_eq!(span.start.column, case.start_column, "{}", case.label);
        assert_eq!(span.end.line, case.end_line, "{}", case.label);
        assert_eq!(span.end.column, case.end_column, "{}", case.label);

        assert_eq!(
            first.expected,
            case.expected
                .iter()
                .map(|token| (*token).to_string())
                .collect::<Vec<_>>(),
            "{} should expose human-readable expectations by name",
            case.label
        );
        for token in &first.expected {
            assert!(
                !token.contains("SymbolId")
                    && !token.contains("symbol ")
                    && !token.starts_with('_'),
                "{} should expose human-readable expected names, got {token}",
                case.label
            );
        }

        let rendered = first.display_with_source(case.source).to_string();
        let expected_byte_range = format!("bytes {}..{}", case.byte_span.start, case.byte_span.end);
        assert!(
            rendered.contains(&expected_byte_range),
            "{} should render byte range {expected_byte_range}: {rendered}",
            case.label
        );
        assert!(
            rendered.contains(&format!("expected one of: {}", case.expected.join(", "))),
            "{} should render the expected-token set: {rendered}",
            case.label
        );
    }
}

/// Canary: generated-parser diagnostic contracts should hold for an object-like
/// grammar with braces, delimited entries, colon separators, and typed values.
///
/// This keeps structured parse errors honest for a common record/object shape
/// before promoting generated parse diagnostics beyond Stabilizing. The
/// product-proof lane runs this exact test under both `pure-rust` and
/// `pure-rust,glr`.
#[test]
fn generated_object_like_parser_error_contract_is_feature_stable() {
    adze_example::object_like_contract::grammar::parse("{ name: 42 }")
        .expect("object-like contract fixture should accept a valid object");

    struct Case {
        label: &'static str,
        source: &'static str,
        byte_span: Range<usize>,
        start_line: usize,
        start_column: usize,
        end_line: usize,
        end_column: usize,
        expected: &'static [&'static str],
    }

    let cases = [
        Case {
            label: "unexpected EOF before object opener",
            source: "",
            byte_span: 0..0,
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 1,
            expected: &["{"],
        },
        Case {
            label: "missing object opener before entry",
            source: "name: 1",
            byte_span: 0..4,
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 5,
            expected: &["{"],
        },
        Case {
            label: "missing colon before value",
            source: "{ name 1 }",
            byte_span: 7..8,
            start_line: 1,
            start_column: 8,
            end_line: 1,
            end_column: 9,
            expected: &[":"],
        },
        Case {
            label: "multiline missing colon before value",
            source: "{\n name 1\n}",
            byte_span: 8..9,
            start_line: 2,
            start_column: 7,
            end_line: 2,
            end_column: 8,
            expected: &[":"],
        },
        Case {
            label: "invalid identifier continuation before colon",
            source: "{ name$: 1 }",
            byte_span: 6..7,
            start_line: 1,
            start_column: 7,
            end_line: 1,
            end_column: 8,
            expected: &[":"],
        },
        Case {
            label: "multibyte invalid identifier continuation before colon",
            source: "{ namé: 1 }",
            byte_span: 5..7,
            start_line: 1,
            start_column: 6,
            end_line: 1,
            end_column: 8,
            expected: &[":"],
        },
        Case {
            label: "invalid value after colon",
            source: "{ name: nope }",
            byte_span: 8..12,
            start_line: 1,
            start_column: 9,
            end_line: 1,
            end_column: 13,
            expected: &["number"],
        },
        Case {
            label: "multiline invalid value after colon",
            source: "{\n name: nope\n}",
            byte_span: 9..13,
            start_line: 2,
            start_column: 8,
            end_line: 2,
            end_column: 12,
            expected: &["number"],
        },
        Case {
            label: "multiline unexpected EOF after entry",
            source: "{\n name: 1\n",
            byte_span: 11..11,
            start_line: 3,
            start_column: 1,
            end_line: 3,
            end_column: 1,
            expected: &["}"],
        },
    ];

    for case in cases {
        let errors = match adze_example::object_like_contract::grammar::parse(case.source) {
            Ok(ast) => panic!("{} unexpectedly parsed as {ast:?}", case.label),
            Err(errors) => errors,
        };

        let first = errors
            .first()
            .unwrap_or_else(|| panic!("{} should produce at least one parse error", case.label));

        assert_eq!(
            first.byte_span(),
            case.byte_span,
            "{} should keep its public byte-span contract",
            case.label
        );

        let span = first.source_span(case.source.as_bytes());
        assert_eq!(span.start.line, case.start_line, "{}", case.label);
        assert_eq!(span.start.column, case.start_column, "{}", case.label);
        assert_eq!(span.end.line, case.end_line, "{}", case.label);
        assert_eq!(span.end.column, case.end_column, "{}", case.label);

        assert_eq!(
            first.expected,
            case.expected
                .iter()
                .map(|token| (*token).to_string())
                .collect::<Vec<_>>(),
            "{} should expose human-readable expectations by name",
            case.label
        );
        for token in &first.expected {
            assert!(
                !token.contains("SymbolId")
                    && !token.contains("symbol ")
                    && !token.starts_with('_'),
                "{} should expose human-readable expected names, got {token}",
                case.label
            );
        }

        let rendered = first.display_with_source(case.source).to_string();
        let expected_byte_range = format!("bytes {}..{}", case.byte_span.start, case.byte_span.end);
        assert!(
            rendered.contains(&expected_byte_range),
            "{} should render byte range {expected_byte_range}: {rendered}",
            case.label
        );
        assert!(
            rendered.contains(&format!("expected one of: {}", case.expected.join(", "))),
            "{} should render the expected-token set: {rendered}",
            case.label
        );
    }
}

#[test]
fn generated_object_like_parser_counts_mixed_ascii_multibyte_lines() {
    let source = "{\n namé: 1 }";
    let errors = adze_example::object_like_contract::grammar::parse(source)
        .expect_err("multibyte invalid identifier continuation on second line should fail");

    let first = errors
        .first()
        .expect("generated parser should return at least one parse error");

    assert_eq!(
        first.byte_span(),
        6..8,
        "diagnostic should cover the full UTF-8 byte width of the invalid scalar"
    );

    let span = first.source_span(source.as_bytes());
    assert_eq!(span.start.line, 2);
    assert_eq!(span.start.column, 5);
    assert_eq!(span.end.line, 2);
    assert_eq!(span.end.column, 7);

    let rendered = first.display_with_source(source).to_string();
    assert!(
        rendered.contains("at 2:5 (bytes 6..8)"),
        "rendered diagnostic should count ASCII and multibyte columns on the second line: {rendered}"
    );
    assert!(
        rendered.ends_with(" namé: 1 }\n    ^"),
        "rendered diagnostic should mark the multibyte scalar on the second line: {rendered}"
    );
}
