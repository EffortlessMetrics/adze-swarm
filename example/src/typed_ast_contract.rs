#[adze::grammar("typed_ast_contract")]
pub mod grammar {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |s| s.parse::<i32>())] i32),

        #[adze::prec_left(1)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }
}

/// Group has three children. Its skipped field must not shift the extracted
/// operands. Add and Bracket each have three children inside a named node.
#[adze::grammar("inline_with_wrapped_siblings")]
pub mod mixed {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |s| s.parse::<u8>())] u8),
        #[adze::prec_left(1)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
        Group(
            #[adze::skip(7)] u8,
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
        #[adze::no_inline]
        Bracket(
            #[adze::leaf(text = "[")] (),
            Box<Expr>,
            #[adze::leaf(text = "]")] (),
        ),
    }
}

#[cfg(all(test, feature = "pure-rust"))]
mod tests {
    use super::mixed::{self, Expr, Expr::*};

    #[test]
    fn test_inline_group_and_wrapped_siblings_retain_distinct_identity() {
        let input = "[1+(2)]";
        let expected = Bracket(
            (),
            Box::new(Add(
                Box::new(Number(1)),
                (),
                Box::new(Group(7, (), Box::new(Number(2)), ())),
            )),
            (),
        );
        let doc = mixed::parse_document(input).unwrap();
        assert!(doc.diagnostics().is_empty());
        assert_eq!(doc.ast::<Expr>().unwrap(), expected);
        assert_eq!(mixed::parse(input).unwrap(), expected);
    }

    #[test]
    fn test_inline_group_keeps_selected_leaf_conversion_failure() {
        let errors = mixed::parse("(256)").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!((errors[0].start, errors[0].end), (1, 4));
        assert!(matches!(
            errors[0].reason,
            adze::errors::ParseErrorReason::ConversionFailed(_)
        ));
    }
}

/// A tuple can retain metadata on either side of its only parsed field.
#[adze::grammar("skipped_single_child")]
pub mod single {
    #[derive(Debug, PartialEq, Eq)]
    pub struct Payload {
        #[adze::leaf(text = "*")]
        pub marker: (),
    }

    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Atom {
        Nested(#[adze::skip(42)] u8, Payload),
        X(#[adze::leaf(text = "x")] (), #[adze::skip(1)] u8),
        #[adze::no_inline]
        Y(#[adze::leaf(text = "y")] (), #[adze::skip(2)] u8),
        Number(
            #[adze::skip(3)] usize,
            #[adze::leaf(pattern = r"\d+", try_transform = |s| s.parse::<u8>())] u8,
            #[adze::skip(4)] usize,
        ),
        Named {
            #[adze::field("body")]
            #[adze::leaf(text = "n", transform = |s| s.to_string())]
            label: String,
            #[adze::skip(5)]
            tag: u8,
        },
        Count {
            #[adze::skip(9)]
            tag: u8,
            #[adze::field("amount")]
            #[adze::leaf(text = "#", try_transform = |s| s.parse::<u8>())]
            value: u8,
        },
        Plain(#[adze::leaf(text = "+")] ()),
    }
}

#[adze::grammar("skipped_single_child_infallible")]
pub mod string_atom {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Atom {
        Text(
            #[adze::skip(1)] usize,
            #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())] String,
        ),
        Label {
            #[adze::skip(2)]
            tag: u8,
            #[adze::field("body")]
            #[adze::leaf(text = "@", transform = |s| s.to_string())]
            title: String,
        },
        End(#[adze::leaf(text = ".")] ()),
    }
}

#[cfg(all(test, feature = "pure-rust"))]
mod single_tests {
    use super::{single, string_atom};

    #[test]
    fn test_sole_child_keeps_the_selected_tuple_and_skipped_values() {
        use single::Atom::{self, *};
        for (source, expected) in [
            ("y", Y((), 2)),
            ("+", Plain(())),
            ("x", X((), 1)),
            ("23", Number(3, 23, 4)),
            (
                "n",
                Named {
                    label: "n".into(),
                    tag: 5,
                },
            ),
            ("*", Nested(42, single::Payload { marker: () })),
        ] {
            let document = single::parse_document(source).unwrap();
            assert!(document.diagnostics().is_empty());
            assert_eq!(document.ast::<Atom>().unwrap(), expected);
            assert_eq!(single::parse(source).unwrap(), expected);
        }
    }

    #[test]
    fn test_sole_child_propagates_conversion_failure_at_the_token() {
        let document = single::parse_document("256").unwrap();
        assert!(document.diagnostics().is_empty());
        for result in [document.ast::<single::Atom>(), single::parse("256")] {
            let errors = result.unwrap_err();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), 0..3);
            assert!(matches!(
                errors[0].reason,
                adze::errors::ParseErrorReason::ConversionFailed(_)
            ));
        }
    }

    #[test]
    fn test_renamed_sole_field_preserves_text_and_conversion_spans() {
        use string_atom::Atom;
        let doc = string_atom::parse_document("@").unwrap();
        assert!(doc.diagnostics().is_empty());
        let expected = Atom::Label {
            tag: 2,
            title: "@".to_string(),
        };
        assert_eq!(doc.ast::<Atom>().unwrap(), expected);
        assert_eq!(string_atom::parse("@").unwrap(), expected);

        let doc = single::parse_document("#").unwrap();
        assert!(doc.diagnostics().is_empty());
        for result in [doc.ast::<single::Atom>(), single::parse("#")] {
            let errors = result.unwrap_err();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), 0..1);
            assert!(matches!(
                errors[0].reason,
                adze::errors::ParseErrorReason::ConversionFailed(_)
            ));
        }
    }

    #[test]
    fn test_infallible_sole_child_keeps_the_selected_transformed_token() {
        use string_atom::Atom;
        let doc = string_atom::parse_document("abc").unwrap();
        assert!(doc.diagnostics().is_empty());
        let expected = Atom::Text(1, "abc".into());
        assert_eq!(doc.ast::<Atom>().unwrap(), expected);
        assert_eq!(string_atom::parse("abc").unwrap(), expected);
        assert_eq!(string_atom::parse(".").unwrap(), Atom::End(()));
    }
}
