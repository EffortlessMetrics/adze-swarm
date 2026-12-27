//! Statements that end with `;`. Tests of syntax errors use this grammar to
//! check that one mistake leaves the statements around it intact.

/// A small language of `let` and `print` statements.
#[adze::grammar("statements")]
pub mod grammar {
    /// One or more statements.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Program {
        /// The statements in source order.
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    /// One statement.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Statement {
        /// `let name = value;`
        Let(
            #[adze::leaf(text = "let")] (),
            #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())] String,
            #[adze::leaf(text = "=")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
        /// `print value;`
        Print(
            #[adze::leaf(text = "print")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
    }

    /// A number or a sum.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Value {
        /// Decimal digits.
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<u32>())] u32),
        /// `left + right`
        #[adze::prec_left(1)]
        Add(Box<Value>, #[adze::leaf(text = "+")] (), Box<Value>),
    }

    /// Whitespace between tokens.
    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

/// One token after `x` that can read far ahead: `aaa…` is a token only once a
/// `b` follows. Tests use it to bound the work that a broken input causes.
#[adze::grammar("far_reading")]
pub mod far_reading {
    /// `x aab`
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Tail {
        /// The literal `x`.
        #[adze::leaf(text = "x")]
        pub start: (),
        /// The token after `x`.
        #[adze::leaf(pattern = r"a+b", transform = |v| v.to_string())]
        pub tail: String,
    }

    /// Whitespace between tokens.
    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}
