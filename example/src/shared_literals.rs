/// Enum variants whose punctuation also appears elsewhere in the grammar.
///
/// Each literal is one token, however many rules use it. A variant must be
/// recognised whichever rule names that token first.
#[adze::grammar("shared_literals")]
pub mod grammar {
    /// `(a,b);c` is a head list, then items that each start with a separator.
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Program {
        pub head: Head,
        #[adze::repeat(non_empty = false)]
        pub items: Vec<Item>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Head {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub names: Vec<Name>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct Item {
        pub separator: Separator,
        pub name: Name,
        pub end: Option<End>,
    }

    /// `,` also separates the head list and `!` also ends an item. Only `;`
    /// is used nowhere else.
    #[derive(Debug, PartialEq)]
    pub enum Separator {
        Comma(#[adze::leaf(text = ",")] ()),
        Semicolon(#[adze::leaf(text = ";")] ()),
        Bang(#[adze::leaf(text = "!")] ()),
    }

    #[derive(Debug, PartialEq)]
    pub struct End {
        #[adze::leaf(text = ".")]
        _dot: (),
        #[adze::leaf(text = "!")]
        _bang: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub text: String,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}
