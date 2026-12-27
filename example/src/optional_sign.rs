//! An optional part whose absence changes which tokens can follow.

/// A sign may precede letters, but not the keyword `do`.
#[adze::grammar("optional_sign")]
pub mod grammar {
    /// The keyword `do`, or letters with an optional sign.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Item {
        /// The keyword alone.
        Do(#[adze::leaf(text = "do")] ()),
        /// Single letters. After a sign, `do` is two of them.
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

#[cfg(test)]
mod tests {
    use super::grammar::{self, Item};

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
