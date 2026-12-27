/// Lists that accept one more separator after their last element.
#[adze::grammar("trailing_separators")]
pub mod grammar {
    /// `[a, b,] x; y/`
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Lists {
        #[adze::leaf(text = "[")]
        _open: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(#[adze::leaf(text = ",")] (), trailing = true)]
        pub names: Vec<Name>,
        #[adze::leaf(text = "]")]
        _close: (),
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(Separator, trailing = true)]
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub words: Vec<String>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub text: String,
    }

    #[derive(Debug, PartialEq)]
    pub enum Separator {
        Semicolon(#[adze::leaf(text = ";")] ()),
        Slash(#[adze::leaf(text = "/")] ()),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}
