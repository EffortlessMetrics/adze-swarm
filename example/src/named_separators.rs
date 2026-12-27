/// Lists whose separator is a grammar type instead of an inline token.
///
/// A separator with its own type is a named node between the elements. It
/// must never be read as an element.
#[adze::grammar("named_separators")]
pub mod grammar {
    /// `a; b / c | 1, 2`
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
