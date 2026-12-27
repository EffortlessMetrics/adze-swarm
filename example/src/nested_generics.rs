//! `>>` closes two type argument lists or shifts, depending on the reading.

/// `List<List<T>> x;` declares a variable. `x >> y;` is an expression.
///
/// The declaration is also a chain of comparisons, so it has a higher score.
#[adze::grammar("nested_generics")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Statement {
        #[adze::prec_dynamic(1)]
        Declare(Type, Name, #[adze::leaf(text = ";")] ()),
        Evaluate(Box<Expr>, #[adze::leaf(text = ";")] ()),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum Type {
        Plain(Name),
        Generic(
            Name,
            #[adze::leaf(text = "<")] (),
            Box<Type>,
            #[adze::leaf(text = ">")] (),
        ),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum Expr {
        Name(Name),
        #[adze::prec_left(1)]
        Less(Box<Expr>, #[adze::leaf(text = "<")] (), Box<Expr>),
        #[adze::prec_left(1)]
        Greater(Box<Expr>, #[adze::leaf(text = ">")] (), Box<Expr>),
        #[adze::prec_left(2)]
        Shift(Box<Expr>, #[adze::leaf(text = ">>")] (), Box<Expr>),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[A-Za-z]+", transform = |s| s.to_string())]
        pub text: String,
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}
