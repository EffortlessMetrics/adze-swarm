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
