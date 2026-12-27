//! Grammars where a small edit changes tokens or empty parts before it.
//! Incremental parsing tests use them.

/// A sign may precede letters, but not the keyword `do`.
#[adze::grammar("optional_sign")]
pub mod optional_sign {
    /// The keyword `do`, or letters with an optional sign.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Item {
        /// The keyword alone.
        Do(#[adze::leaf(text = "do")] ()),
        /// Single letters. After a sign, `do` is two of them.
        #[adze::no_inline]
        Letters(Option<Sign>, #[adze::repeat(non_empty = true)] Vec<Letter>),
    }

    /// A minus sign.
    #[derive(Debug, PartialEq, Eq)]
    pub struct Sign {
        #[adze::leaf(text = "-")]
        _minus: (),
    }

    /// One lowercase letter.
    #[derive(Debug, PartialEq, Eq)]
    pub struct Letter {
        /// The letter.
        #[adze::leaf(pattern = r"[a-z]", transform = |v| v.to_string())]
        pub text: String,
    }
}

/// Operators that turn into a comment once the final slash is typed.
#[adze::grammar("comment_or_operators")]
pub mod comment_or_operators {
    /// The characters of an unfinished comment, each as its own token.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Operators {
        #[adze::leaf(text = "/")]
        _slash: (),
        #[adze::leaf(text = "*")]
        _star: (),
        #[adze::leaf(text = "a")]
        _letter: (),
        #[adze::leaf(text = "*")]
        _second_star: (),
        #[adze::leaf(text = "/")]
        _last: Option<()>,
    }

    /// A block comment.
    #[adze::extra]
    pub struct Comment {
        #[adze::leaf(pattern = r"/\*[^*]*\*+(?:[^/*][^*]*\*+)*/")]
        _comment: (),
    }
}

/// An empty part that the longer token `ab` rules out.
#[adze::grammar("empty_or_tight")]
pub mod empty_or_tight {
    /// Loose parts, or the single token `ab`.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Item {
        /// An optional gap and a body.
        #[adze::no_inline]
        Parts(Option<Gap>, Body),
        /// `ab` needs an exclamation mark.
        #[adze::no_inline]
        Tight(#[adze::leaf(text = "ab")] (), #[adze::leaf(text = "!")] ()),
    }

    /// An underscore. When it is missing, an empty node stands in its place.
    #[derive(Debug, PartialEq, Eq)]
    pub struct Gap {
        #[adze::leaf(text = "_")]
        _marker: (),
    }

    /// `b`, optionally after `a`.
    #[derive(Debug, PartialEq, Eq)]
    pub struct Body {
        #[adze::leaf(text = "a")]
        _source: Option<()>,
        #[adze::leaf(text = "b")]
        _word: (),
    }
}

#[cfg(test)]
mod tests {
    use super::optional_sign::{self as grammar, Item};

    #[test]
    fn a_sign_turns_the_keyword_into_letters() {
        assert_eq!(grammar::parse("do").unwrap(), Item::Do(()));
        for (source, signed, count) in [("o", false, 1), ("-do", true, 2)] {
            let Item::Letters(sign, letters) = grammar::parse(source).unwrap() else {
                panic!("{source} is letters");
            };
            assert_eq!((sign.is_some(), letters.len()), (signed, count));
        }
    }
}
