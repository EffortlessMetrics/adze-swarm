//! Seven operator levels, one of them numbered far above the rest.
//!
//! From loosest to tightest: `=`, `or`, `and`, `==`, `+`, `*`, `^`. Assignment
//! and power group to the right. The others group to the left. Parentheses
//! override all of them.

#[adze::grammar("operator_levels")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<i32>())] i32),
        Name(
            #[adze::word]
            #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())]
            String,
        ),
        #[adze::prec_right(1)]
        Assign(Box<Expr>, #[adze::leaf(text = "=")] (), Box<Expr>),
        #[adze::prec_left(2)]
        Or(Box<Expr>, #[adze::leaf(text = "or")] (), Box<Expr>),
        #[adze::prec_left(3)]
        And(Box<Expr>, #[adze::leaf(text = "and")] (), Box<Expr>),
        #[adze::prec_left(4)]
        Equal(Box<Expr>, #[adze::leaf(text = "==")] (), Box<Expr>),
        #[adze::prec_left(5)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
        #[adze::prec_left(6)]
        Mul(Box<Expr>, #[adze::leaf(text = "*")] (), Box<Expr>),
        #[adze::prec_right(1000)]
        Pow(Box<Expr>, #[adze::leaf(text = "^")] (), Box<Expr>),
        Group(
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _space: (),
    }
}
