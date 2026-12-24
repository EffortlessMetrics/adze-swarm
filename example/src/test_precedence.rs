//! Multiplication binds more tightly than subtraction. Both associate left.
use crate::arithmetic::grammar;

pub fn test_precedence() {
    println!("Operator precedence and associativity");
    for input in ["1 - 2 * 3", "1 * 2 - 3", "1 - 2 - 3", "1 * 2 * 3"] {
        match grammar::parse(input) {
            Ok(tree) => println!("  {input} = {tree:?}"),
            Err(errors) => eprintln!("  {input}: {errors:?}"),
        }
    }
}

/// Prefix negation and left-associative subtraction use the same token.
#[adze::grammar("signed_expression")]
pub mod signed {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<u16>())] u16),
        #[adze::prec_left(1)]
        Sub(Box<Expr>, #[adze::leaf(text = "-")] (), Box<Expr>),
        #[adze::prec_left(2)]
        Mul(Box<Expr>, #[adze::leaf(text = "*")] (), Box<Expr>),
        #[adze::prec(3)]
        Neg(#[adze::leaf(text = "-")] (), Box<Expr>),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}

#[cfg(all(test, feature = "pure-rust"))]
#[test]
fn prefix_and_infix_minus_have_distinct_precedence() {
    use signed::Expr::{Mul, Neg, Number, Sub};
    let n = |value| Box::new(Number(value));
    let neg = |value| Box::new(Neg((), n(value)));
    for (text, expected) in [
        ("8 - 3 - 1", Sub(Box::new(Sub(n(8), (), n(3))), (), n(1))),
        ("8--3-1", Sub(Box::new(Sub(n(8), (), neg(3))), (), n(1))),
        ("-8*2-1", Sub(Box::new(Mul(neg(8), (), n(2))), (), n(1))),
        ("8-3*-1", Sub(n(8), (), Box::new(Mul(n(3), (), neg(1))))),
    ] {
        let parsed = signed::parse(text).expect("typed expression");
        let doc = signed::parse_document(text).expect("expression document");
        assert!(
            doc.diagnostics().is_empty(),
            "{text}: {:?}",
            doc.diagnostics()
        );
        assert_eq!(doc.outcome().as_str(), "complete", "{text}");
        assert_eq!(doc.tree().root().byte_range(), 0..text.len(), "{text}");
        let extracted = doc.ast::<signed::Expr>().expect("document AST");
        assert_eq!((&parsed, &extracted), (&expected, &expected), "{text}");
    }
}
