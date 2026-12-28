// Compiled verbatim in the native and both Tree-sitter consumers. An optional
// list is absent, or it has every element. With two ways to be empty, a GLR
// parser could drop the elements.

#[adze::grammar("optional_lists")]
mod optional_lists {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Lists {
        #[adze::leaf(text = "[")]
        pub open: (),
        pub plain: Option<Vec<Word>>,
        #[adze::leaf(text = "|")]
        pub first: (),
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub delimited: Option<Vec<Word>>,
        #[adze::leaf(text = "|")]
        pub second: (),
        #[adze::repeat(non_empty = true)]
        pub non_empty: Option<Vec<Word>>,
        #[adze::leaf(text = "|")]
        pub third: (),
        #[adze::delimited(#[adze::leaf(text = ",")] (), trailing = true)]
        #[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())]
        pub tokens: Option<Box<Vec<String>>>,
        #[adze::leaf(text = "]")]
        pub close: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct Word(#[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())] pub String);
}

#[adze::grammar("optional_list_variants")]
mod optional_list_variants {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        Named {
            #[adze::leaf(text = "n")]
            key: (),
            words: Option<Vec<Digit>>,
            #[adze::leaf(text = ";")]
            end: (),
        },
        Tuple(
            #[adze::leaf(text = "t")] (),
            #[adze::delimited(#[adze::leaf(text = ",")] ())] Option<Vec<Digit>>,
            #[adze::leaf(text = "!")] (),
        ),
        // The mark has the label of the list before it.
        Labelled {
            #[adze::leaf(text = "l")]
            key: (),
            #[adze::field("part")]
            words: Option<Vec<Digit>>,
            #[adze::field("part")]
            #[adze::leaf(text = "?")]
            mark: (),
        },
    }

    #[derive(Debug, PartialEq)]
    pub struct Digit(#[adze::leaf(pattern = "[0-9]", transform = |v| v.to_string())] pub String);
}

#[cfg(test)]
mod optional_list_tests {
    use super::optional_list_variants::{Digit, Item};
    use super::optional_lists::{Lists, Word};

    pub(super) const LISTS: [(&str, [&str; 4]); 7] = [
        ("[|||]", ["", "", "", ""]),
        ("[a|||]", ["a", "", "", ""]),
        ("[abc|||]", ["abc", "", "", ""]),
        ("[|a,b,c||]", ["", "abc", "", ""]),
        ("[||abc|]", ["", "", "abc", ""]),
        ("[|||a,b,c,]", ["", "", "", "abc"]),
        ("[a|b|c|d]", ["a", "b", "c", "d"]),
    ];

    pub(super) fn lists(parts: [&str; 4]) -> Lists {
        let text = |part: &str| -> Option<Vec<String>> {
            (!part.is_empty()).then(|| part.chars().map(String::from).collect())
        };
        let words = |part| text(part).map(|list| list.into_iter().map(Word).collect());
        let [plain, delimited, non_empty, tokens] = parts;
        Lists {
            open: (),
            plain: words(plain),
            first: (),
            delimited: words(delimited),
            second: (),
            non_empty: words(non_empty),
            third: (),
            tokens: text(tokens).map(Box::new),
            close: (),
        }
    }

    pub(super) fn variants() -> [(&'static str, Item); 9] {
        let digits = |part: &str| -> Option<Vec<Digit>> {
            (!part.is_empty()).then(|| part.chars().map(|c| Digit(c.into())).collect())
        };
        let named = |part| Item::Named {
            key: (),
            words: digits(part),
            end: (),
        };
        let tuple = |part| Item::Tuple((), digits(part), ());
        let labelled = |part| Item::Labelled {
            key: (),
            words: digits(part),
            mark: (),
        };
        [
            ("n;", named("")),
            ("n1;", named("1")),
            ("n123;", named("123")),
            ("t!", tuple("")),
            ("t1!", tuple("1")),
            ("t1,2,3!", tuple("123")),
            ("l?", labelled("")),
            ("l1?", labelled("1")),
            ("l123?", labelled("123")),
        ]
    }

    #[test]
    fn a_struct_keeps_the_elements_of_an_optional_list() {
        for (source, parts) in LISTS {
            let value = super::optional_lists::parse(source).unwrap();
            assert_eq!(value, lists(parts), "{source}");
        }
    }

    #[test]
    fn a_variant_keeps_the_elements_of_an_optional_list() {
        for (source, expected) in variants() {
            let value = super::optional_list_variants::parse(source).unwrap();
            assert_eq!(value, expected, "{source}");
        }
    }
}
