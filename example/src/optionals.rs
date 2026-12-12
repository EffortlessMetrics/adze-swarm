#[adze::grammar("optionals")]
#[allow(dead_code)]
pub mod grammar {
    use adze::Spanned;

    #[adze::language]
    #[derive(Debug)]
    pub struct Language {
        #[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())]
        pub v: Option<i32>,
        #[adze::leaf(text = "_")]
        pub _s: (),
        pub t: Spanned<Option<Number>>,
        #[adze::leaf(text = ".")]
        pub _d: Option<()>,
    }

    #[derive(Debug)]
    pub struct Number {
        #[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())]
        pub v: i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_grammar() {
        insta::assert_debug_snapshot!(grammar::parse("_"));
        insta::assert_debug_snapshot!(grammar::parse("_."));
        insta::assert_debug_snapshot!(grammar::parse("1_"));
        insta::assert_debug_snapshot!(grammar::parse("1_."));
        insta::assert_debug_snapshot!(grammar::parse("1_2"));
        insta::assert_debug_snapshot!(grammar::parse("1_2."));
        insta::assert_debug_snapshot!(grammar::parse("_2"));
        insta::assert_debug_snapshot!(grammar::parse("_2."));
    }

    #[test]
    fn optional_missing_all_optionals() {
        // Only the required separator "_" present
        insta::assert_debug_snapshot!("bare_separator", grammar::parse("_"));
    }

    #[test]
    fn test_optional_present_and_absent_exact_values_1062() {
        // #1062/#876: every present/absent combination of the three optional
        // fields returns its exact typed value; the Spanned nested optional
        // keeps the inner value's range, or a zero-width range at the
        // position where it would have started when absent.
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
            ("1_.", Some(1), None, (2, 2), Some(())),
            ("1_2", Some(1), Some(2), (2, 3), None),
            ("1_2.", Some(1), Some(2), (2, 3), Some(())),
            ("_2", None, Some(2), (1, 2), None),
            ("_2.", None, Some(2), (1, 2), Some(())),
            ("42_7.", Some(42), Some(7), (3, 4), Some(())),
        ];
        for (input, v, t, span, d) in cases {
            let parsed =
                grammar::parse(input).unwrap_or_else(|e| panic!("{input:?} parses: {e:?}"));
            assert_eq!(parsed.v, *v, "leading optional for {input:?}");
            assert_eq!(
                parsed.t.value.as_ref().map(|n| n.v),
                *t,
                "nested optional for {input:?}"
            );
            assert_eq!(parsed.t.span, *span, "nested optional span for {input:?}");
            assert_eq!(parsed._d, *d, "trailing optional for {input:?}");
            if let Some(inner) = &parsed.t.value {
                assert_eq!(
                    &input[parsed.t.span.0..parsed.t.span.1],
                    &inner.v.to_string(),
                    "span slices exactly its digits for {input:?}"
                );
            }
        }
        let doc = grammar::parse_document("1_2.").expect("document parses");
        let via_doc: grammar::Language = doc.ast().expect("typed ast extracts");
        assert_eq!(via_doc.v, Some(1));
        assert_eq!(via_doc.t.value.as_ref().map(|n| n.v), Some(2));
        assert_eq!(via_doc.t.span, (2, 3));
        assert_eq!(via_doc._d, Some(()));
    }

    #[test]
    fn test_optional_overflow_is_structured_conversion_error_1062() {
        // #1062/#864: lexically valid digits beyond i32 are a structured
        // ConversionFailed over the exact token range, never a panic (the
        // previous `transform = |v| v.parse().unwrap()`) or a default.
        use adze::errors::ParseErrorReason;

        let parsed =
            grammar::parse("2147483647_").unwrap_or_else(|e| panic!("i32::MAX parses: {e:?}"));
        assert_eq!(parsed.v, Some(i32::MAX));

        for (input, span, via_document) in [
            ("2147483648_", 0..10, false),
            ("_2147483648", 1..11, false),
            ("2147483648_", 0..10, true),
        ] {
            let errors = if via_document {
                let doc = grammar::parse_document(input).expect("document syntax is valid");
                doc.ast::<grammar::Language>()
                    .expect_err("document extraction reports overflow")
            } else {
                grammar::parse(input).expect_err("overflow is a conversion error")
            };
            let first = errors.first().expect("at least one conversion error");
            assert!(
                matches!(first.reason, ParseErrorReason::ConversionFailed(_)),
                "overflow is ConversionFailed for {input:?}: {first:?}"
            );
            assert_eq!(first.byte_span(), span, "token range for {input:?}");
        }
    }

    #[test]
    fn optional_error_cases() {
        // Missing required separator
        assert!(grammar::parse("1").is_err());
        // Just a dot
        assert!(grammar::parse(".").is_err());
        // Empty
        assert!(grammar::parse("").is_err());
        // Number without separator
        assert!(grammar::parse("42").is_err());
        // Double separator
        assert!(grammar::parse("1__2").is_err());
    }

    #[test]
    fn test_optional_large_in_range_numbers_exact_1062() {
        let parsed = grammar::parse("9999_9999.").expect("in-range numbers parse");
        assert_eq!(parsed.v, Some(9999));
        assert_eq!(parsed.t.value.as_ref().map(|n| n.v), Some(9999));
        assert_eq!(parsed.t.span, (5, 9));
        assert_eq!(parsed._d, Some(()));
    }
}

/// An optional marker occupies one tuple slot, even when absent.
#[adze::grammar("optional_tuple_marker")]
pub mod tuple_marker {
    use adze::Spanned;

    #[derive(Debug)]
    #[adze::language]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |s| s.parse::<u8>())] u8),
        Bracket(
            #[adze::leaf(text = "[")] (),
            #[adze::leaf(text = "!")] Spanned<Option<()>>,
            #[adze::skip(7)] u8,
            Box<Expr>,
            #[adze::leaf(text = "]")] (),
        ),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }
}

#[adze::grammar("optional_tuple_pair")]
pub mod tuple_pair {
    use adze::Spanned;

    #[derive(Debug)]
    #[adze::language]
    pub struct Pair(
        #[adze::leaf(text = "(")] pub (),
        #[adze::leaf(text = "x", transform = |s| s.to_string())] pub Option<String>,
        #[adze::leaf(text = "y")] pub Spanned<Option<()>>,
        #[adze::leaf(text = ")")] pub (),
    );
}

#[cfg(all(test, feature = "pure-rust"))]
mod tuple_tests {
    use super::{tuple_marker, tuple_pair};

    #[test]
    fn test_optional_tuple_marker_keeps_absence_location_and_following_value() {
        use tuple_marker::Expr::{self, *};
        for (input, value, span) in [
            ("[1]", None, (1, 1)),
            ("[!1]", Some(()), (1, 2)),
            ("[ 1 ]", None, (2, 2)),
            ("[ ! 1 ]", Some(()), (2, 3)),
        ] {
            let document = tuple_marker::parse_document(input).unwrap();
            assert!(document.diagnostics().is_empty(), "{input}");
            for tree in [
                tuple_marker::parse(input).unwrap(),
                document.ast::<Expr>().unwrap(),
            ] {
                let Bracket((), marker, tag, next, ()) = tree else {
                    panic!("{input}: {tree:?}")
                };
                assert_eq!((marker.value, marker.span), (value, span), "{input}");
                assert_eq!(tag, 7);
                assert!(matches!(*next, Number(1)), "{input}: {next:?}");
            }
        }
    }

    #[test]
    fn test_optional_marker_leaves_conversion_failures_on_the_number() {
        for (input, span) in [("[256]", 1..4), ("[!256]", 2..5)] {
            let doc = tuple_marker::parse_document(input).unwrap();
            assert!(doc.diagnostics().is_empty());
            for result in [tuple_marker::parse(input), doc.ast::<tuple_marker::Expr>()] {
                let errors = result.unwrap_err();
                assert_eq!(errors.len(), 1);
                assert_eq!(errors[0].byte_span(), span);
                assert!(matches!(
                    errors[0].reason,
                    adze::errors::ParseErrorReason::ConversionFailed(_)
                ));
            }
        }
    }

    #[test]
    fn test_adjacent_infallible_optional_tuple_fields_are_independent() {
        for (input, x, y, span) in [
            ("()", None, None, (1, 1)),
            ("(x)", Some("x"), None, (2, 2)),
            ("(y)", None, Some(()), (1, 2)),
            ("(xy)", Some("x"), Some(()), (2, 3)),
        ] {
            let doc = tuple_pair::parse_document(input).unwrap();
            assert!(doc.diagnostics().is_empty(), "{input}");
            for pair in [
                tuple_pair::parse(input).unwrap(),
                doc.ast::<tuple_pair::Pair>().unwrap(),
            ] {
                assert_eq!(pair.1.as_deref(), x, "{input}");
                assert_eq!((pair.2.value, pair.2.span), (y, span), "{input}");
            }
        }
    }
}
