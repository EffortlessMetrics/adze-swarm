#[adze::grammar("field_test")]
pub mod grammar {
    #[adze::language]
    #[derive(PartialEq, Eq, Debug)]
    pub enum Expression {
        Binary {
            #[adze::field("left")]
            left: Box<Expression>,
            #[adze::field("operator")]
            op: BinaryOp,
            #[adze::field("right")]
            right: Box<Expression>,
        },
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())] i32),
    }

    #[derive(PartialEq, Eq, Debug)]
    pub enum BinaryOp {
        #[adze::leaf(text = "+")]
        Add(()),
        #[adze::leaf(text = "-")]
        Sub(()),
        #[adze::leaf(text = "*")]
        Mul(()),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

#[cfg(test)]
mod tests {
    use super::grammar::*;

    #[test]
    fn test_field_names() {
        let expected = Expression::Binary {
            left: Box::new(Expression::Number(1)),
            op: BinaryOp::Add(()),
            right: Box::new(Expression::Number(2)),
        };

        let input = "1 + 2";
        let doc = parse_document(input).unwrap();
        assert!(doc.diagnostics().is_empty());
        assert_eq!(parse(input).unwrap(), expected);
        assert_eq!(doc.ast::<Expression>().unwrap(), expected);
    }

    #[test]
    fn test_field_expression_reports_overflow() {
        use adze::errors::ParseErrorReason;

        let input = "1 + 2147483648";
        let doc = parse_document(input).unwrap();
        assert!(doc.diagnostics().is_empty());
        for result in [parse(input), doc.ast::<Expression>()] {
            let errors = result.expect_err("overflow");
            assert_eq!(errors.len(), 1);
            assert!(matches!(
                errors[0].reason,
                ParseErrorReason::ConversionFailed(_)
            ));
            assert_eq!(errors[0].byte_span(), 4..14);
        }
    }
}
