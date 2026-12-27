//! A dynamic score chooses between complete readings of the same input.

/// `a * b;` is a pointer declaration or a product.
#[adze::grammar("scored_statement")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Statement {
        Multiply(
            Value,
            #[adze::leaf(text = "*")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
        #[adze::prec_dynamic(1)]
        Declare(
            Name,
            #[adze::leaf(text = "*")] (),
            Name,
            #[adze::leaf(text = ";")] (),
        ),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())]
        pub text: String,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Value {
        pub name: Name,
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}

/// The same grammar with the declaration scored below the product.
#[adze::grammar("penalized_statement")]
pub mod penalized {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Statement {
        Multiply(
            Value,
            #[adze::leaf(text = "*")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
        #[adze::prec_dynamic(-1)]
        Declare(
            Name,
            #[adze::leaf(text = "*")] (),
            Name,
            #[adze::leaf(text = ";")] (),
        ),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())]
        pub text: String,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Value {
        pub name: Name,
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}
