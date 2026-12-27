//! A declared level also applies when the operator sits in its own rule.

/// Operators and argument lists are separate types here, so the ranked rules
/// contain no operator token themselves.
#[adze::grammar("nested_operator_expression")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Expr {
        Name(#[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())] String),
        #[adze::prec_right(1)]
        Assign(Box<Expr>, Assign, Box<Expr>),
        #[adze::prec_left(2)]
        Sum(Box<Expr>, SumOp, Box<Expr>),
        #[adze::prec_left(3)]
        Product(Box<Expr>, ProductOp, Box<Expr>),
        #[adze::prec_right(4)]
        Neg(Minus, Box<Expr>),
        #[adze::prec_left(5)]
        Call(Box<Expr>, Arguments),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Assign(#[adze::leaf(text = "=")] ());

    #[derive(Debug, PartialEq, Eq)]
    pub enum SumOp {
        Add(#[adze::leaf(text = "+")] ()),
        Subtract(Minus),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Minus(#[adze::leaf(text = "-")] ());

    #[derive(Debug, PartialEq, Eq)]
    pub enum ProductOp {
        Multiply(#[adze::leaf(text = "*")] ()),
        Divide(#[adze::leaf(text = "/")] ()),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Arguments {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub values: Vec<Expr>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}

#[cfg(all(test, feature = "pure-rust"))]
mod tests {
    use super::grammar::{self, Expr, ProductOp, SumOp};

    fn show(expr: &Expr) -> String {
        match expr {
            Expr::Name(name) => name.clone(),
            Expr::Assign(a, _, b) => format!("({} = {})", show(a), show(b)),
            Expr::Sum(a, op, b) => {
                let op = if matches!(op, SumOp::Add(_)) {
                    '+'
                } else {
                    '-'
                };
                format!("({} {op} {})", show(a), show(b))
            }
            Expr::Product(a, op, b) => {
                let multiply = matches!(op, ProductOp::Multiply(_));
                let op = if multiply { '*' } else { '/' };
                format!("({} {op} {})", show(a), show(b))
            }
            Expr::Neg(_, a) => format!("(-{})", show(a)),
            Expr::Call(a, args) => {
                let args: Vec<_> = args.values.iter().map(show).collect();
                format!("{}({})", show(a), args.join(", "))
            }
        }
    }

    #[test]
    fn operators_in_their_own_rules_follow_the_enclosing_level() {
        for (text, expected) in [
            ("a - b - c", "((a - b) - c)"),
            ("a - b + c", "((a - b) + c)"),
            ("a / b * c", "((a / b) * c)"),
            ("a + b * c", "(a + (b * c))"),
            ("a * b + c", "((a * b) + c)"),
            ("a * b - c", "((a * b) - c)"),
            ("-a - b", "((-a) - b)"),
            ("-a * b", "((-a) * b)"),
            ("a = b = c", "(a = (b = c))"),
            ("a = b + c", "(a = (b + c))"),
            ("-f(x)", "(-f(x))"),
            ("a * f(b - c - d, e)(g)", "(a * f(((b - c) - d), e)(g))"),
        ] {
            let parsed = grammar::parse(text).expect(text);
            assert_eq!(show(&parsed), expected, "{text}");
            let doc = grammar::parse_document(text).expect(text);
            assert!(doc.diagnostics().is_empty(), "{text}");
            assert!(doc.ambiguities().is_empty(), "{text}");
        }
    }
}
