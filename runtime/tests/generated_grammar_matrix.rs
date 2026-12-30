//! Generated-grammar feature matrix proof (issue #876, PR-1 proved subset).
//!
//! Each test maps to one row of
//! `docs/product/GENERATED_GRAMMAR_FEATURE_MATRIX.md`. Only constructs with
//! exact-value assertions belong here; unproved constructs stay `Gap` rows in
//! the matrix document and must not be asserted as supported.

use adze_example::fielded_precedence_typed_cst_contract::grammar::Expr as FieldedExpr;
use adze_example::typed_ast_contract::grammar::Expr;

/// Row: regex leaf + transform closure (`\d+` -> `i32`).
#[test]
fn test_regex_leaf_transform_valid_number_exact_value() {
    let parsed =
        adze_example::typed_ast_contract::grammar::parse("42").expect("number should parse");
    assert_eq!(parsed, Expr::Number(42));
}

/// Row: fallible leaf transform (`try_transform`, #864). Valid values keep
/// their exact typed shape; an overflowing digit string returns a
/// structured conversion diagnostic over the token range instead of
/// panicking or defaulting.
#[test]
fn test_fallible_transform_overflow_structured_error() {
    use adze::errors::ParseErrorReason;

    let parsed =
        adze_example::typed_ast_contract::grammar::parse("2147483647").expect("i32::MAX parses");
    assert_eq!(parsed, Expr::Number(i32::MAX));

    let errors = adze_example::typed_ast_contract::grammar::parse("2147483648")
        .expect_err("one past i32::MAX must be a conversion error");
    let first = errors.first().expect("at least one conversion error");
    assert!(
        matches!(first.reason, ParseErrorReason::ConversionFailed(_)),
        "overflow should be a conversion failure: {first:?}"
    );
    assert_eq!(first.byte_span(), 0..10);
}

/// Row: `Option<T>` and optional fields (#1062). Present/absent
/// combinations return exact values; the nested `Spanned<Option<_>>`
/// keeps its value range (zero-width when absent), and overflow in an
/// optional leaf is a structured conversion error, not a panic.
#[test]
fn test_optional_fields_exact_values_and_overflow() {
    use adze::errors::ParseErrorReason;
    use adze_example::optionals::grammar::{Language, parse, parse_document};

    type Case = (
        &'static str,
        Option<i32>,
        Option<i32>,
        (usize, usize),
        Option<()>,
    );
    let cases: &[Case] = &[
        ("_", None, None, (1, 1), None),
        ("_.", None, None, (1, 1), Some(())),
        ("1_", Some(1), None, (2, 2), None),
        ("1_2.", Some(1), Some(2), (2, 3), Some(())),
        ("_2", None, Some(2), (1, 2), None),
        ("42_7.", Some(42), Some(7), (3, 4), Some(())),
    ];
    for (input, v, t, span, d) in cases {
        let parsed = parse(input).unwrap_or_else(|e| panic!("{input:?} parses: {e:?}"));
        assert_eq!(parsed.v, *v, "leading optional for {input:?}");
        assert_eq!(parsed.t.value.as_ref().map(|n| n.v), *t, "{input:?}");
        assert_eq!(parsed.t.span, *span, "span for {input:?}");
        assert_eq!(parsed._d, *d, "trailing optional for {input:?}");
    }

    let document = parse_document("1_2.").expect("document parses");
    let via_doc: Language = document.ast().expect("document AST extracts");
    assert_eq!(via_doc.v, Some(1));
    assert_eq!(via_doc.t.value.as_ref().map(|n| n.v), Some(2));
    assert_eq!(via_doc.t.span, (2, 3));

    let errors = parse("2147483648_").expect_err("overflow is a conversion error");
    let first = errors.first().expect("at least one conversion error");
    assert!(
        matches!(first.reason, ParseErrorReason::ConversionFailed(_)),
        "overflow should be a conversion failure: {first:?}"
    );
    assert_eq!(first.byte_span(), 0..10);
}

/// Row: tuple enum variant + `Box<T>` recursion + `#[adze::prec_left(1)]`.
/// Left associativity is asserted by exact tree shape, not parse success.
#[test]
fn test_tuple_variant_box_recursion_prec_left_exact_shape() {
    let parsed = adze_example::typed_ast_contract::grammar::parse("1 + 2 + 3")
        .expect("addition chain should parse");
    assert_eq!(
        parsed,
        Expr::Add(
            Box::new(Expr::Add(
                Box::new(Expr::Number(1)),
                (),
                Box::new(Expr::Number(2)),
            )),
            (),
            Box::new(Expr::Number(3)),
        )
    );
}

/// Row: extras (whitespace) are skipped around tokens and operators.
#[test]
fn test_extras_whitespace_skipped_exact_value() {
    let parsed = adze_example::typed_ast_contract::grammar::parse("  1   +   2  ")
        .expect("spaced addition should parse");
    assert_eq!(
        parsed,
        Expr::Add(Box::new(Expr::Number(1)), (), Box::new(Expr::Number(2)),)
    );
}

/// Row: named-field struct variants + two precedence levels.
/// `*` binds tighter than `+`, asserted by exact tree shape.
#[test]
fn test_named_fields_precedence_levels_exact_shape() {
    let parsed = adze_example::fielded_precedence_typed_cst_contract::grammar::parse("1 + 2 * 3")
        .expect("precedence expression should parse");
    assert_eq!(
        parsed,
        FieldedExpr::Add {
            left: Box::new(FieldedExpr::Number(1)),
            operator: (),
            right: Box::new(FieldedExpr::Mul {
                left: Box::new(FieldedExpr::Number(2)),
                operator: (),
                right: Box::new(FieldedExpr::Number(3)),
            }),
        }
    );
}

/// Row: delimited non-empty repetition (CSV list, #876/#1062).
/// Exact values, order, spans and container span; delimiters/whitespace
/// never become leaf text. Empty/leading/trailing delimiters are rejected
/// under the explicit `non_empty = true` contract in `example/src/csv_list.rs`.
#[test]
fn test_delimited_nonempty_repetition_exact_values() {
    type SpannedItems = (Vec<(String, (usize, usize))>, (usize, usize));
    fn exact(input: &str) -> SpannedItems {
        let parsed = adze_example::csv_list::grammar::parse(input)
            .unwrap_or_else(|errors| panic!("{input:?} parses: {errors:?}"));
        (
            parsed
                .items
                .value
                .iter()
                .map(|item| (item.value.clone(), item.span))
                .collect(),
            parsed.items.span,
        )
    }
    assert_eq!(
        exact("alpha"),
        (vec![("alpha".to_string(), (0, 5))], (0, 5))
    );
    assert_eq!(
        exact("alpha, beta"),
        (
            vec![("alpha".to_string(), (0, 5)), ("beta".to_string(), (7, 11))],
            (0, 11)
        )
    );
    assert_eq!(
        exact("a,b,c"),
        (
            vec![
                ("a".to_string(), (0, 1)),
                ("b".to_string(), (2, 3)),
                ("c".to_string(), (4, 5))
            ],
            (0, 5)
        )
    );
    for input in ["", ", alpha", "alpha,", "123"] {
        assert!(
            adze_example::csv_list::grammar::parse(input).is_err(),
            "{input:?} must be rejected by the non-empty delimited contract"
        );
    }
    let doc =
        adze_example::csv_list::grammar::parse_document("alpha, beta").expect("document parses");
    let via_doc: adze_example::csv_list::grammar::CsvList = doc.ast().expect("typed ast extracts");
    let doc_items: Vec<(String, (usize, usize))> = via_doc
        .items
        .value
        .iter()
        .map(|item| (item.value.clone(), item.span))
        .collect();
    assert_eq!(
        doc_items,
        vec![("alpha".to_string(), (0, 5)), ("beta".to_string(), (7, 11))]
    );
    assert_eq!(via_doc.items.span, (0, 11));
}

/// Row: `parse()` and `parse_document().ast()` agree on the same input
/// (typed extraction vs canonical document truth, SPEC-0012).
#[test]
fn test_parse_and_document_when_clean_input_ast_agrees() {
    let source = "1 + 2 * 3";
    let parsed = adze_example::fielded_precedence_typed_cst_contract::grammar::parse(source)
        .expect("typed parse should succeed");
    let document =
        adze_example::fielded_precedence_typed_cst_contract::grammar::parse_document(source)
            .expect("document parse should succeed");
    let from_document: FieldedExpr = document
        .ast()
        .expect("document should extract the same typed AST");
    assert_eq!(from_document, parsed);
}

#[test]
fn test_prec_right_power_exact_shape() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    use adze_example::right_associative_power::grammar::{Expr, language, parse, parse_document};

    assert_eq!(
        engine_dispatch_for_language(language()),
        EngineDispatch::DeterministicLr
    );

    let source = "2^3^4";
    let expected = Expr::Pow(
        Box::new(Expr::Number(2)),
        (),
        Box::new(Expr::Pow(
            Box::new(Expr::Number(3)),
            (),
            Box::new(Expr::Number(4)),
        )),
    );
    assert_eq!(parse(source).expect("power chain parses"), expected);
    let document = parse_document(source).expect("power chain document parses");
    assert!(
        document.diagnostics().is_empty(),
        "{:?}",
        document.diagnostics()
    );
    assert_eq!(
        document.ast::<Expr>().expect("power AST extracts"),
        expected
    );
}

/// Row: undelimited `Vec<T>` repetition (#876/#1062). Zero-or-more accepts
/// empty input and returns exact values, order, and spans; whitespace never
/// becomes leaf text. `parse()` and `parse_document().ast()` agree, and
/// non-numeric or delimiter input is rejected with bounded diagnostics.
#[test]
fn test_undelimited_repetition_exact_values() {
    use adze_example::repetitions::grammar2::{NumberList, parse, parse_document};

    type Items = Vec<(i32, (usize, usize))>;
    fn exact(input: &str) -> (Items, (usize, usize)) {
        let parsed = parse(input).unwrap_or_else(|errors| panic!("{input:?} parses: {errors:?}"));
        (
            parsed
                .numbers
                .value
                .iter()
                .map(|item| (item.value, item.span))
                .collect(),
            parsed.numbers.span,
        )
    }
    assert_eq!(exact(""), (vec![], (0, 0)));
    assert_eq!(exact("42"), (vec![(42, (0, 2))], (0, 2)));
    assert_eq!(exact("1 2"), (vec![(1, (0, 1)), (2, (2, 3))], (0, 3)));
    assert_eq!(
        exact("1 2 3 4 5"),
        (
            vec![
                (1, (0, 1)),
                (2, (2, 3)),
                (3, (4, 5)),
                (4, (6, 7)),
                (5, (8, 9))
            ],
            (0, 9)
        )
    );

    let document = parse_document("1 2").expect("document parses");
    let via_doc: NumberList = document.ast().expect("typed ast extracts");
    let doc_items: Items = via_doc
        .numbers
        .value
        .iter()
        .map(|item| (item.value, item.span))
        .collect();
    assert_eq!(doc_items, vec![(1, (0, 1)), (2, (2, 3))]);
    assert_eq!(via_doc.numbers.span, (0, 3));

    for input in ["abc", "1, 2"] {
        assert!(
            parse(input).is_err(),
            "{input:?} must not become a prefix AST"
        );
    }
}

/// A nullable list may be empty. Once its first element exists, an empty
/// slot is an ordered None with a zero-width span at that delimiter.
#[test]
fn test_nullable_list_empty_and_missing_entries() {
    use adze::document::ParseOutcome;
    use adze::errors::ParseErrorReason;
    use adze_example::repetitions::grammar3::{NumberList, parse, parse_document};

    for (source, values) in [
        ("", vec![]),
        ("1,", vec![(Some(1), (0, 1)), (None, (2, 2))]),
        (
            "1,, 2,",
            vec![
                (Some(1), (0, 1)),
                (None, (2, 2)),
                (Some(2), (4, 5)),
                (None, (6, 6)),
            ],
        ),
    ] {
        let document = parse_document(source).expect("list document");
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert!(document.diagnostics().is_empty(), "{source:?}");
        assert_eq!(document.validate_children(), Ok(()), "{source:?}");
        for list in [
            parse(source).expect("typed list"),
            document.ast::<NumberList>().expect("document list"),
        ] {
            assert_eq!(list.metadata, 123);
            assert_eq!(list.numbers.span, (0, source.len()), "{source:?}");
            let items: Vec<_> = list
                .numbers
                .value
                .iter()
                .map(|item| (item.value, item.span))
                .collect();
            assert_eq!(items, values, "{source:?}");
        }
    }

    assert!(parse(",1").is_err(), "a leading blank is not a tail slot");
    let source = "1,, 2147483648";
    let document = parse_document(source).expect("syntactically valid overflow");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    for errors in [
        parse(source).expect_err("overflow must not become None"),
        document
            .ast::<NumberList>()
            .expect_err("overflow in a selected slot"),
    ] {
        let first = errors.first().expect("conversion failure");
        assert!(matches!(
            first.reason,
            ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(first.byte_span(), 4..14);
    }
}

/// Row: keyword-versus-identifier word tokens (#876). A literal keyword plus
/// a `#[adze::word]` leaf keeps the keyword boundary: `if` followed by a
/// word parses with the exact word value, while the glued `ifhello` and
/// uppercase or empty inputs are rejected. The binding grammar below
/// exercises the corresponding `Spanned<String>` field.
#[test]
fn test_keyword_boundary_word_token_exact_values() {
    use adze_example::words::grammar::parse;

    for word in ["hello", "iffy", "hello_world", "___"] {
        let parsed = parse(&format!("if {word}"))
            .unwrap_or_else(|errors| panic!("{word:?} parses: {errors:?}"));
        assert_eq!(parsed.word(), word, "exact word value for {word:?}");
    }
    for input in ["ifhello", "if HELLO", "", "   ", "123", "hello"] {
        assert!(parse(input).is_err(), "{input:?} must be rejected");
    }
}

/// Row: a keyword pattern that leaves only the letter case open keeps the
/// boundary of a text keyword.
#[test]
fn test_any_case_keyword_boundary() {
    use adze_example::words::any_case::{parse, parse_document};

    for (source, column, table) in [
        ("select x", "x", None),
        ("SELECT inner iN selected", "inner", Some("selected")),
        ("Select x in\ny", "x", Some("y")),
    ] {
        let query = parse(source).unwrap_or_else(|errors| panic!("{source:?}: {errors:?}"));
        assert_eq!(query.column.text, column, "{source:?}");
        let found = query
            .source
            .as_ref()
            .map(|source| source.table.text.as_str());
        assert_eq!(found, table, "{source:?}");
    }
    for source in ["selectx", "SELECTED", "select x INSERT", "select x iny"] {
        assert!(parse(source).is_err(), "{source:?} must be rejected");
        let document = parse_document(source).expect("a document with errors");
        assert!(!document.diagnostics().is_empty(), "{source:?}");
    }
}

/// Row: a word's byte span excludes the keyword, comments and surrounding trivia.
#[test]
fn test_word_leaf_byte_spans() {
    use adze_example::words::binding::{self, Binding};

    for (source, name, span, value) in [
        ("let x=0", "x", (4, 5), 0),
        ("let letter = 7", "letter", (4, 10), 7),
        ("let let=12", "let", (4, 7), 12),
        ("let # λ\r\n x=7", "x", (11, 12), 7),
        ("# café\r\nlet _key = 42 # done", "_key", (13, 17), 42),
    ] {
        let document = binding::parse_document(source).expect("binding document");
        assert!(document.diagnostics().is_empty(), "{source:?}");
        assert_eq!(document.source_slice(span.0..span.1), Some(name));
        for parsed in [
            binding::parse(source).expect("typed binding"),
            document.ast::<Binding>().expect("document AST"),
        ] {
            assert_eq!(parsed.name.value, name, "{source:?}");
            assert_eq!(parsed.name.span, span, "{source:?}");
            assert_eq!(parsed.value, value, "{source:?}");
        }
    }

    // A keyword prefix cannot split a longer word into two valid tokens.
    assert!(binding::parse("letx=0").is_err());
    for (source, span) in [("let = 0", 4..5), ("let X = 0", 4..5), ("let λ=0", 4..6)] {
        let errors = binding::parse(source).expect_err(source);
        assert_eq!(errors[0].byte_span(), span);
        assert_eq!(errors[0].expected, ["identifier"]);

        let document = binding::parse_document(source).expect("error document");
        let diagnostic = &document.diagnostics()[0];
        assert_eq!(diagnostic.byte_span(), span);
        assert_eq!(diagnostic.expected, ["identifier"]);
        assert_eq!(diagnostic.found.as_deref(), Some(&source[span]));
        assert!(document.ast::<Binding>().is_err(), "{source:?}");
    }
}
