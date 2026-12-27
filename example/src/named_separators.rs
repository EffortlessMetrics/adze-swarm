/// Lists whose separator is a grammar type instead of an inline token.
///
/// A separator with its own type is a named node between the elements. It
/// must never be read as an element.
#[adze::grammar("named_separators")]
pub mod grammar {
    /// `a; b / c | 1, 2 | x; y`
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Lists {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(Separator)]
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub words: Vec<String>,
        #[adze::leaf(text = "|")]
        _bar: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(Comma)]
        pub numbers: Vec<Number>,
        #[adze::leaf(text = "|")]
        _second_bar: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(_Hidden)]
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub hidden: Vec<String>,
    }

    /// The parser drops this wrapper and leaves its field on the separator.
    /// The field looks like the one that lists give to their elements.
    #[derive(Debug, PartialEq)]
    pub struct _Hidden {
        pub inner_vec_element: Separator,
    }

    #[derive(Debug, PartialEq)]
    pub enum Separator {
        Semicolon(#[adze::leaf(text = ";")] ()),
        Slash(#[adze::leaf(text = "/")] ()),
    }

    #[derive(Debug, PartialEq)]
    pub struct Comma {
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct Number {
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<u16>())]
        pub value: u16,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}

/// The same list after an expression that needs the ambiguous parser.
#[adze::grammar("named_separators_ambiguous")]
pub mod ambiguous {
    /// `1 + 2 * 3 | a, b`
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Program {
        pub expression: Expression,
        #[adze::leaf(text = "|")]
        pub _bar: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(Comma)]
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub words: Vec<String>,
    }

    /// `Add` and `Multiply` have no precedence on purpose.
    #[derive(Debug, PartialEq)]
    pub enum Expression {
        Number(#[adze::leaf(pattern = r"[0-9]+", transform = |s| s.to_owned())] String),
        Add(
            Box<Expression>,
            #[adze::leaf(text = "+")] (),
            Box<Expression>,
        ),
        Multiply(
            Box<Expression>,
            #[adze::leaf(text = "*")] (),
            Box<Expression>,
        ),
    }

    #[derive(Debug, PartialEq)]
    pub struct Comma {
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}
